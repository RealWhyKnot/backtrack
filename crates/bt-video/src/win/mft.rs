use std::sync::atomic::{AtomicBool, Ordering};

use bt_core::media::VideoCodec;
use bt_num::{saturate, truncate};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncAdaptiveMode, CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
    CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncNumWorkerThreads, CODECAPI_AVEncVideoForceKeyFrame,
    CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate, IMFAttributes, IMFMediaType, IMFSample,
    IMFTransform, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
    MF_MT_YUV_MATRIX, MFCreateAttributes, MFCreateMediaType, MFMediaType_Video,
    MFNominalRange_16_235, MFSampleExtension_CleanPoint, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFTEnum2, MFVideoFormat_AV1,
    MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    MFVideoPrimaries_BT709, MFVideoTransFunc_709, MFVideoTransferMatrix_BT709,
    eAVEncAV1VProfile_Main_420_8, eAVEncAdaptiveMode_None, eAVEncCommonRateControlMode_CBR,
    eAVEncCommonRateControlMode_PeakConstrainedVBR, eAVEncCommonRateControlMode_UnconstrainedVBR,
    eAVEncH264VProfile_High, eAVEncH265VProfile_Main_420_8,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, PWSTR};

use crate::choice::{encoder_display_name, vendor_label};
use crate::win::dxgi::DxgiAdapter;
use crate::{Adapter, EncoderInfo};

pub(super) fn subtype(codec: VideoCodec) -> GUID {
    match codec {
        VideoCodec::H264 => MFVideoFormat_H264,
        VideoCodec::Hevc => MFVideoFormat_HEVC,
        VideoCodec::Av1 => MFVideoFormat_AV1,
    }
}

pub(super) fn luid_bytes(luid_hex: &str) -> Option<[u8; 8]> {
    let value = u64::from_str_radix(luid_hex, 16).ok()?;
    let high = saturate::<u32, _>(value >> 32);
    let low = truncate::<u32, _>(value);
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&low.to_le_bytes());
    bytes[4..].copy_from_slice(&high.to_le_bytes());
    Some(bytes)
}

pub(super) fn hardware_encoders(luid_hex: &str, codec: VideoCodec) -> Vec<IMFActivate> {
    let Some(luid) = luid_bytes(luid_hex) else {
        return Vec::new();
    };
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype(codec),
    };
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: `attributes` is a writable local.
    if unsafe { MFCreateAttributes(&raw mut attributes, 1) }.is_err() {
        return Vec::new();
    }
    let Some(attributes) = attributes else {
        return Vec::new();
    };
    // SAFETY: `attributes` is live, and `luid` outlives the call.
    if unsafe { attributes.SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid) }.is_err() {
        return Vec::new();
    }
    let mut array: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: `input`, `output` and `attributes` outlive the call, and `array` and `count` are writable locals.
    let found = unsafe {
        MFTEnum2(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&raw const input),
            Some(&raw const output),
            &attributes,
            &raw mut array,
            &raw mut count,
        )
    };
    if found.is_err() || array.is_null() {
        return Vec::new();
    }
    let mut list = Vec::with_capacity(saturate::<usize, _>(count));
    for idx in 0..saturate::<usize, _>(count) {
        // SAFETY: `idx` is below the `count` MFTEnum2 wrote, and each entry is read exactly once.
        if let Some(activate) = unsafe { array.add(idx).read() } {
            list.push(activate);
        }
    }
    // SAFETY: `array` came from MFTEnum2 and is freed exactly once, after every entry was moved out.
    unsafe { CoTaskMemFree(Some(array.cast_const().cast())) };
    list
}

pub(super) fn friendly_name(activate: &IMFActivate) -> String {
    let mut text = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: `activate` is live, and `text` and `len` are writable locals.
    if unsafe {
        activate.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &raw mut text, &raw mut len)
    }
    .is_err()
    {
        return String::new();
    }
    // SAFETY: GetAllocatedString wrote a NUL-terminated string into `text`.
    let name = unsafe { text.to_string() }.unwrap_or_default();
    // SAFETY: `text` came from GetAllocatedString and is freed exactly once.
    unsafe { CoTaskMemFree(Some(text.0.cast_const().cast())) };
    name
}

pub(super) fn describe_adapter(entry: &DxgiAdapter) -> Adapter {
    let vendor = vendor_label(entry.vendor_id, &entry.name);
    let mut encoders = Vec::new();
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
        for activate in hardware_encoders(&entry.luid, codec) {
            encoders.push(EncoderInfo {
                codec,
                name: encoder_display_name(&friendly_name(&activate), &vendor, codec),
                hardware: true,
            });
        }
    }
    Adapter {
        luid: entry.luid.clone(),
        name: entry.name.clone(),
        vendor_id: entry.vendor_id,
        dedicated_vram: entry.dedicated_vram,
        integrated: entry.integrated,
        encoders,
    }
}

pub(super) fn pack(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

pub(super) struct TypeSpec {
    pub subtype: GUID,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: Option<u32>,
    pub profile: Option<u32>,
}

pub(super) fn video_type(spec: &TypeSpec) -> windows::core::Result<IMFMediaType> {
    // SAFETY: Media Foundation is started, and every GUID and value outlives its call.
    unsafe {
        let media_type = MFCreateMediaType()?;
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &raw const spec.subtype)?;
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(spec.width, spec.height))?;
        media_type.SetUINT64(&MF_MT_FRAME_RATE, pack(spec.fps, 1))?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        media_type.SetUINT32(
            &MF_MT_INTERLACE_MODE,
            saturate::<u32, _>(MFVideoInterlace_Progressive.0),
        )?;
        media_type.SetUINT32(
            &MF_MT_VIDEO_PRIMARIES,
            saturate::<u32, _>(MFVideoPrimaries_BT709.0),
        )?;
        media_type.SetUINT32(
            &MF_MT_TRANSFER_FUNCTION,
            saturate::<u32, _>(MFVideoTransFunc_709.0),
        )?;
        media_type.SetUINT32(
            &MF_MT_YUV_MATRIX,
            saturate::<u32, _>(MFVideoTransferMatrix_BT709.0),
        )?;
        media_type.SetUINT32(
            &MF_MT_VIDEO_NOMINAL_RANGE,
            saturate::<u32, _>(MFNominalRange_16_235.0),
        )?;
        if let Some(bitrate) = spec.bitrate {
            media_type.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
        }
        if let Some(profile) = spec.profile {
            media_type.SetUINT32(&MF_MT_MPEG2_PROFILE, profile)?;
        }
        Ok(media_type)
    }
}

pub(super) fn profile(codec: VideoCodec) -> u32 {
    match codec {
        VideoCodec::H264 => saturate::<u32, _>(eAVEncH264VProfile_High.0),
        VideoCodec::Hevc => saturate::<u32, _>(eAVEncH265VProfile_Main_420_8.0),
        VideoCodec::Av1 => saturate::<u32, _>(eAVEncAV1VProfile_Main_420_8.0),
    }
}

pub(super) struct RateSettings {
    pub bitrate: u32,
    pub gop: u32,
    pub worker_threads: Option<u32>,
}

static REJECTIONS_REPORTED: AtomicBool = AtomicBool::new(false);

pub(super) fn apply_codec_settings(api: &ICodecAPI, settings: &RateSettings) -> &'static str {
    let mut rejected: Vec<String> = Vec::new();
    let mut check = |name: &str, result: windows::core::Result<()>| {
        if let Err(error) = result {
            rejected.push(format!("{name} ({:#x})", error.code().0));
        }
    };
    // SAFETY: `api` is live, and `key` and the variant outlive the call.
    let set_u32 = |key: &GUID, value: u32| unsafe { api.SetValue(key, &VARIANT::from(value)) };
    // SAFETY: `api` is live, and `key` and the variant outlive the call.
    let set_bool = |key: &GUID, value: bool| unsafe { api.SetValue(key, &VARIANT::from(value)) };
    let mut mode = "CBR";
    for (candidate, name) in [
        (eAVEncCommonRateControlMode_PeakConstrainedVBR, "peak VBR"),
        (eAVEncCommonRateControlMode_UnconstrainedVBR, "VBR"),
        (eAVEncCommonRateControlMode_CBR, "CBR"),
    ] {
        if set_u32(
            &CODECAPI_AVEncCommonRateControlMode,
            candidate.0.cast_unsigned(),
        )
        .is_ok()
        {
            mode = name;
            break;
        }
    }
    check(
        "mean bitrate",
        set_u32(&CODECAPI_AVEncCommonMeanBitRate, settings.bitrate),
    );
    if mode == "peak VBR" {
        check(
            "peak bitrate",
            set_u32(
                &CODECAPI_AVEncCommonMaxBitRate,
                settings.bitrate.saturating_mul(3) / 2,
            ),
        );
    }
    check("GOP size", set_u32(&CODECAPI_AVEncMPVGOPSize, settings.gop));
    check(
        "B-frame count",
        set_u32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0),
    );
    check("low latency", set_bool(&CODECAPI_AVLowLatencyMode, true));
    check(
        "adaptive mode",
        set_u32(
            &CODECAPI_AVEncAdaptiveMode,
            saturate::<u32, _>(eAVEncAdaptiveMode_None.0),
        ),
    );
    if let Some(threads) = settings.worker_threads {
        check(
            "worker threads",
            set_u32(&CODECAPI_AVEncNumWorkerThreads, threads),
        );
    }
    if !rejected.is_empty() && !REJECTIONS_REPORTED.swap(true, Ordering::Relaxed) {
        tracing::info!(
            "the encoder ignored these settings: {}",
            rejected.join(", ")
        );
    }
    mode
}

pub(super) fn force_keyframe(api: &ICodecAPI) {
    // SAFETY: `api` is live, and the key and variant outlive the call.
    let _ = unsafe { api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32)) };
}

pub(super) fn stream_ids(transform: &IMFTransform) -> (u32, u32) {
    let mut inputs = [0u32; 1];
    let mut outputs = [0u32; 1];
    // SAFETY: `transform` is live, and both arrays are writable locals of one id each.
    match unsafe { transform.GetStreamIDs(&mut inputs, &mut outputs) } {
        Ok(()) => (inputs[0], outputs[0]),
        Err(_) => (0, 0),
    }
}

pub(super) struct OutputSample {
    pub sample: IMFSample,
    pub time: i64,
    pub clean_point: bool,
}

pub(super) fn read_output(sample: &IMFSample, out: &mut Vec<u8>) -> windows::core::Result<()> {
    // SAFETY: the locked span is only read within `len` bytes and the buffer is unlocked before the block ends.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = std::ptr::null_mut();
        let mut len = 0u32;
        buffer.Lock(&raw mut data, None, Some(&raw mut len))?;
        out.clear();
        if !data.is_null() && len > 0 {
            out.extend_from_slice(std::slice::from_raw_parts(data, saturate::<usize, _>(len)));
        }
        buffer.Unlock()?;
    }
    Ok(())
}

pub(super) fn describe_output(sample: IMFSample) -> OutputSample {
    // SAFETY: `sample` is live.
    let time = unsafe { sample.GetSampleTime() }.unwrap_or(0);
    // SAFETY: `sample` is live, and the GUID is a static.
    let clean_point = unsafe { sample.GetUINT32(&MFSampleExtension_CleanPoint) }.unwrap_or(0) != 0;
    OutputSample {
        sample,
        time,
        clean_point,
    }
}

pub(super) fn sequence_header(transform: &IMFTransform, stream: u32) -> Option<Vec<u8>> {
    // SAFETY: `transform` is live and `stream` is one of its output ids.
    let current = unsafe { transform.GetOutputCurrentType(stream) }.ok()?;
    // SAFETY: `current` is live, and the GUID is a static.
    let size = unsafe { current.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) }.ok()?;
    let mut blob = vec![0u8; saturate::<usize, _>(size)];
    // SAFETY: `blob` is sized to the blob size reported just above.
    unsafe { current.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None) }.ok()?;
    Some(blob)
}
