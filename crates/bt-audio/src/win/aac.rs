use bt_core::clock::Hns;
use bt_core::media::AudioConfig;
use bt_num::saturate;
use windows::Win32::Media::MediaFoundation::{
    IMFMediaBuffer, IMFMediaType, IMFSample, IMFTransform, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_MT_USER_DATA, MFAudioFormat_AAC, MFAudioFormat_PCM, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Audio, MFT_MESSAGE_COMMAND_DRAIN,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::GUID;

use crate::encoder::{
    AacEncode, AacFrame, aac_config, audio_specific_config, nearest_supported_kbps,
};
use crate::timeline::OUTPUT_RATE;
use crate::win::media_buffer::{LockedBuffer, copy_pcm};
use bt_core::win::{Apartment, MediaFoundation};

pub(crate) const CLSID_AAC_ENCODER: GUID = GUID::from_u128(0x93af0c51_2275_45d2_a35b_f2ba21caed00);
const AAC_LC_LEVEL_2: u32 = 0x29;
const HEAAC_INFO_BYTES: usize = 12;
const FRAME_SAMPLES: u32 = 1024;

pub(crate) fn start_media_foundation() -> Result<MediaFoundation, String> {
    MediaFoundation::start().map_err(|err| {
        tracing::debug!("start Media Foundation: {err}");
        "Media Foundation isn't available. Install the Windows Media Feature Pack to record audio."
            .to_string()
    })
}

pub(crate) fn audio_type(subtype: GUID, bits: u32) -> windows::core::Result<IMFMediaType> {
    // SAFETY: Media Foundation is started on this thread, and every GUID reference outlives its call.
    unsafe {
        let media_type = MFCreateMediaType()?;
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &raw const subtype)?;
        media_type.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bits)?;
        media_type.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, OUTPUT_RATE)?;
        media_type.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        Ok(media_type)
    }
}

pub(crate) struct OutputSlot {
    sample: IMFSample,
    buffer: IMFMediaBuffer,
}

impl OutputSlot {
    pub(crate) fn new(size: u32) -> windows::core::Result<OutputSlot> {
        // SAFETY: Media Foundation is started on this thread, and the buffer stays referenced by the slot.
        unsafe {
            let sample = MFCreateSample()?;
            let buffer = MFCreateMemoryBuffer(size.max(4096))?;
            sample.AddBuffer(&buffer)?;
            Ok(OutputSlot { sample, buffer })
        }
    }
}

pub(crate) enum Pulled {
    Frame { time: i64, duration: i64 },
    NeedInput,
}

pub(crate) fn pull_output(
    transform: &IMFTransform,
    slot: &OutputSlot,
    out: &mut Vec<u8>,
) -> windows::core::Result<Pulled> {
    // SAFETY: the output buffer array and its sample live until ProcessOutput returns, and the ManuallyDrop fields are released below.
    unsafe {
        slot.buffer.SetCurrentLength(0)?;
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            dwStreamID: 0,
            pSample: std::mem::ManuallyDrop::new(Some(slot.sample.clone())),
            dwStatus: 0,
            pEvents: std::mem::ManuallyDrop::new(None),
        }];
        let mut status = 0u32;
        let result = transform.ProcessOutput(0, &mut buffers, &raw mut status);
        std::mem::ManuallyDrop::drop(&mut buffers[0].pSample);
        std::mem::ManuallyDrop::drop(&mut buffers[0].pEvents);
        match result {
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                return Ok(Pulled::NeedInput);
            }
            Err(error) => return Err(error),
            Ok(()) => {}
        }
        let time = slot.sample.GetSampleTime().unwrap_or(0);
        let duration = slot.sample.GetSampleDuration().unwrap_or(0);
        let locked = LockedBuffer::lock(&slot.buffer)?;
        out.clear();
        out.extend_from_slice(locked.filled());
        Ok(Pulled::Frame { time, duration })
    }
}

pub(crate) struct MfAacEncoder {
    transform: IMFTransform,
    input_sample: IMFSample,
    input_buffer: IMFMediaBuffer,
    output: OutputSlot,
    bytes: Vec<u8>,
    config: AudioConfig,
    _media_foundation: MediaFoundation,
    _com: Apartment,
}

// SAFETY: the encoder's COM objects are only touched by the thread that owns the encoder, one call at a time.
unsafe impl Send for MfAacEncoder {}

impl MfAacEncoder {
    pub(crate) fn new(bitrate_kbps: u32) -> Result<MfAacEncoder, String> {
        let com = Apartment::mta();
        let media_foundation = start_media_foundation()?;
        let kbps = nearest_supported_kbps(bitrate_kbps);
        let failed = |step: &str, err: windows::core::Error| {
            format!("The AAC audio encoder failed ({step}: {err}).")
        };
        // SAFETY: Media Foundation is started on this thread, and every type and GUID outlives its call.
        unsafe {
            let transform: IMFTransform = CoCreateInstance(&CLSID_AAC_ENCODER, None, CLSCTX_INPROC_SERVER)
                .map_err(|err| {
                    tracing::debug!("create the AAC encoder: {err}");
                    "The Windows AAC audio encoder isn't available. Install the Windows Media Feature Pack to record audio.".to_string()
                })?;
            let output =
                audio_type(MFAudioFormat_AAC, 16).map_err(|err| failed("output type", err))?;
            output
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 1000 / 8)
                .map_err(|err| failed("bitrate", err))?;
            output
                .SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)
                .map_err(|err| failed("payload", err))?;
            output
                .SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, AAC_LC_LEVEL_2)
                .map_err(|err| failed("profile", err))?;
            transform
                .SetOutputType(0, &output, 0)
                .map_err(|err| failed("SetOutputType", err))?;
            let input =
                audio_type(MFAudioFormat_PCM, 16).map_err(|err| failed("input type", err))?;
            input
                .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)
                .map_err(|err| failed("block align", err))?;
            input
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, OUTPUT_RATE * 4)
                .map_err(|err| failed("input rate", err))?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(|err| failed("SetInputType", err))?;
            let current = transform
                .GetOutputCurrentType(0)
                .map_err(|err| failed("GetOutputCurrentType", err))?;
            let codec_private = specific_config_from(&current)
                .unwrap_or_else(|| audio_specific_config(OUTPUT_RATE, 2));
            let info = transform
                .GetOutputStreamInfo(0)
                .map_err(|err| failed("GetOutputStreamInfo", err))?;
            if info.dwFlags & saturate::<u32, _>(MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0) != 0 {
                return Err(
                    "The AAC audio encoder on this PC isn't compatible, so audio can't be recorded.".into(),
                );
            }
            let output_slot =
                OutputSlot::new(info.cbSize).map_err(|err| failed("output buffer", err))?;
            let input_sample = MFCreateSample().map_err(|err| failed("input sample", err))?;
            let input_buffer = MFCreateMemoryBuffer(FRAME_SAMPLES * 4)
                .map_err(|err| failed("input buffer", err))?;
            input_sample
                .AddBuffer(&input_buffer)
                .map_err(|err| failed("input sample", err))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|err| failed("begin streaming", err))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|err| failed("start of stream", err))?;
            Ok(MfAacEncoder {
                transform,
                input_sample,
                input_buffer,
                output: output_slot,
                bytes: Vec::with_capacity(2048),
                config: aac_config(kbps, codec_private),
                _media_foundation: media_foundation,
                _com: com,
            })
        }
    }

    fn drain_output(&mut self, out: &mut dyn FnMut(AacFrame<'_>)) -> Result<(), String> {
        loop {
            match pull_output(&self.transform, &self.output, &mut self.bytes)
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?
            {
                Pulled::NeedInput => return Ok(()),
                Pulled::Frame { time, duration } => {
                    if self.bytes.is_empty() {
                        continue;
                    }
                    let pts = Hns(time).to_timescale_rounded(OUTPUT_RATE);
                    let duration = if duration > 0 {
                        saturate::<u32, _>(Hns(duration).to_timescale_rounded(OUTPUT_RATE))
                    } else {
                        FRAME_SAMPLES
                    };
                    out(AacFrame {
                        pts,
                        duration: duration.max(1),
                        data: &self.bytes,
                    });
                }
            }
        }
    }
}

trait RoundedTimescale {
    fn to_timescale_rounded(self, timescale: u32) -> i64;
}

impl RoundedTimescale for Hns {
    fn to_timescale_rounded(self, timescale: u32) -> i64 {
        let scaled = i128::from(self.0) * i128::from(timescale);
        let per = i128::from(Hns::PER_SECOND);
        saturate::<i64, _>((scaled + per / 2).div_euclid(per))
    }
}

fn specific_config_from(media_type: &IMFMediaType) -> Option<Vec<u8>> {
    // SAFETY: `blob` is sized to the blob size the media type reported.
    unsafe {
        let size = saturate::<usize, _>(media_type.GetBlobSize(&MF_MT_USER_DATA).ok()?);
        if size <= HEAAC_INFO_BYTES {
            return None;
        }
        let mut blob = vec![0u8; size];
        media_type.GetBlob(&MF_MT_USER_DATA, &mut blob, None).ok()?;
        Some(blob[HEAAC_INFO_BYTES..].to_vec())
    }
}

impl AacEncode for MfAacEncoder {
    fn config(&self) -> AudioConfig {
        self.config.clone()
    }

    fn encode(
        &mut self,
        pcm: &[i16],
        pts: i64,
        out: &mut dyn FnMut(AacFrame<'_>),
    ) -> Result<(), String> {
        let copied = {
            let mut locked = LockedBuffer::lock(&self.input_buffer)
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?;
            copy_pcm(locked.space(), pcm)
        };
        // SAFETY: Media Foundation is started on this thread and the sample belongs to this encoder.
        unsafe {
            self.input_buffer
                .SetCurrentLength(saturate::<u32, _>(copied))
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?;
            let time = Hns::from_timescale(pts, OUTPUT_RATE).0;
            let frames = saturate::<i64, _>(copied / 4);
            self.input_sample
                .SetSampleTime(time)
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?;
            self.input_sample
                .SetSampleDuration(Hns::from_timescale(frames, OUTPUT_RATE).0)
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?;
            self.transform
                .ProcessInput(0, &self.input_sample, 0)
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?;
        }
        self.drain_output(out)
    }

    fn finish(&mut self, out: &mut dyn FnMut(AacFrame<'_>)) -> Result<(), String> {
        // SAFETY: `self.transform` is a live encoder owned by this struct.
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            self.transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                .map_err(|err| format!("The AAC audio encoder failed: {err}"))?;
        }
        self.drain_output(out)
    }
}
