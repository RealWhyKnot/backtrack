use std::path::Path;

use bt_num::{float_to_int, int_to_f64};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR,
    IWICImagingFactory, WICBitmapEncoderNoCache,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer2, IMFSample, IMFSourceReader, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_VIDEO_ROTATION,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF2DBuffer_LockFlags_Read, MFCreateMediaType, MFMediaType_Video, MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PROPVARIANT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::core::{GUID, Interface};

use super::session::{MfGuard, open_reader};

struct VideoFrameFormat {
    width: u32,
    height: u32,
    stride: i32,
    crop: (u32, u32, u32, u32),
}

fn read_video_format(reader: &IMFSourceReader, stream_idx: u32) -> Option<VideoFrameFormat> {
    // SAFETY: `reader` is a live IMFSourceReader COM object.
    let media_type = unsafe { reader.GetCurrentMediaType(stream_idx) }.ok()?;
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }.ok()?;
    if subtype != MFVideoFormat_RGB32 {
        return None;
    }
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    if unsafe { media_type.GetUINT32(&MF_MT_VIDEO_ROTATION) }.unwrap_or(0) != 0 {
        return None;
    }
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    let size = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }.ok()?;
    let width = u32::try_from(size >> 32).ok()?;
    let height = u32::try_from(size & 0xffff_ffff).ok()?;
    let packed = i32::try_from(width.checked_mul(4)?).ok()?;
    if packed <= 0 || height == 0 {
        return None;
    }
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    let stride =
        unsafe { media_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.map_or(packed, u32::cast_signed);
    let mut area = [0u8; 16];
    // SAFETY: `area` is a 16-byte local buffer for MFVideoArea.
    let crop = match unsafe { media_type.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area, None) }
    {
        Ok(()) => parse_aperture(&area, width, height),
        Err(_) => (0, 0, width, height),
    };
    Some(VideoFrameFormat {
        width,
        height,
        stride,
        crop,
    })
}

fn parse_aperture(area: &[u8; 16], width: u32, height: u32) -> (u32, u32, u32, u32) {
    let left = i16::from_le_bytes([area[2], area[3]]);
    let top = i16::from_le_bytes([area[6], area[7]]);
    let crop_w = i32::from_le_bytes([area[8], area[9], area[10], area[11]]);
    let crop_h = i32::from_le_bytes([area[12], area[13], area[14], area[15]]);
    let left = u32::try_from(left).unwrap_or(0).min(width);
    let top = u32::try_from(top).unwrap_or(0).min(height);
    let crop_w = u32::try_from(crop_w).unwrap_or(0).min(width - left);
    let crop_h = u32::try_from(crop_h).unwrap_or(0).min(height - top);
    if crop_w == 0 || crop_h == 0 {
        (0, 0, width, height)
    } else {
        (left, top, crop_w, crop_h)
    }
}

fn read_first_video_sample(
    reader: &IMFSourceReader,
    stream_idx: u32,
    at: f64,
) -> Option<(IMFSample, VideoFrameFormat)> {
    if at > 0.0 {
        let pos_100ns = float_to_int::<i64, _>((at * 10_000_000.0).round());
        let prop = PROPVARIANT::from(pos_100ns);
        // SAFETY: `reader` is live and `GUID::zeroed()` denotes 100-ns time format.
        unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &raw const prop) }.ok()?;
    }
    let mut format = read_video_format(reader, stream_idx)?;
    for _ in 0..8 {
        let mut flags = 0u32;
        let mut sample: Option<IMFSample> = None;
        // SAFETY: out-pointers are valid for the duration of ReadSample.
        unsafe {
            reader.ReadSample(
                stream_idx,
                0,
                None,
                Some(&raw mut flags),
                None,
                Some(&raw mut sample),
            )
        }
        .ok()?;
        if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0.cast_unsigned()) != 0 {
            format = read_video_format(reader, stream_idx)?;
        }
        if let Some(sample) = sample {
            return Some((sample, format));
        }
        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0.cast_unsigned()) != 0 {
            break;
        }
    }
    None
}

pub(crate) fn thumbnail_native(path: &Path, at: f64, width: u32) -> Option<Vec<u8>> {
    let _guard = MfGuard::start()?;
    let reader = open_reader(path, true)?;
    let all_streams = MF_SOURCE_READER_ALL_STREAMS.0.cast_unsigned();
    let video_stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0.cast_unsigned();
    // SAFETY: `reader` is a live IMFSourceReader COM object.
    unsafe {
        reader.SetStreamSelection(all_streams, false).ok()?;
        reader.SetStreamSelection(video_stream, true).ok()?;
        let out_type = MFCreateMediaType().ok()?;
        out_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .ok()?;
        out_type
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .ok()?;
        reader
            .SetCurrentMediaType(video_stream, None, &out_type)
            .ok()?;
    }

    let (sample, format) = match read_first_video_sample(&reader, video_stream, at) {
        Some(found) => found,
        None if at > 0.0 => {
            let zero = PROPVARIANT::from(0_i64);
            // SAFETY: `reader` is live; seeks back to start of stream.
            unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &raw const zero) }.ok()?;
            read_first_video_sample(&reader, video_stream, 0.0)?
        }
        None => return None,
    };

    let (_, _, crop_w, crop_h) = format.crop;
    if crop_w == 0 || crop_h == 0 {
        return None;
    }
    let dst_w = width;
    let scaled_h = u32::try_from(
        (u64::from(crop_h) * u64::from(dst_w) + u64::from(crop_w) / 2) / u64::from(crop_w),
    )
    .ok()?;
    let dst_h = (scaled_h.max(2) + 1) & !1;
    let bgr = downscale_sample_to_bgr24(&sample, &format, dst_w, dst_h)?;
    encode_bgr24_jpeg(&bgr, dst_w, dst_h)
}

fn downscale_sample_to_bgr24(
    sample: &IMFSample,
    format: &VideoFrameFormat,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    // SAFETY: buffer stays locked while reading checked slice bounds.
    unsafe {
        let buffer = if sample.GetBufferCount().ok()? == 1 {
            sample.GetBufferByIndex(0).ok()?
        } else {
            sample.ConvertToContiguousBuffer().ok()?
        };
        if let Ok(planar) = buffer.cast::<IMF2DBuffer2>() {
            let mut scanline = std::ptr::null_mut();
            let mut pitch = 0i32;
            let mut start = std::ptr::null_mut();
            let mut length = 0u32;
            planar
                .Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &raw mut scanline,
                    &raw mut pitch,
                    &raw mut start,
                    &raw mut length,
                )
                .ok()?;
            let len = usize::try_from(length).unwrap_or(0);
            let res = if start.is_null() || len > isize::MAX.unsigned_abs() {
                None
            } else {
                scanline.addr().checked_sub(start.addr()).and_then(|first| {
                    box_scale_bgra_to_bgr24(
                        std::slice::from_raw_parts(start.cast_const(), len),
                        first,
                        isize::try_from(pitch).ok()?,
                        format,
                        dst_w,
                        dst_h,
                    )
                })
            };
            let _ = planar.Unlock2D();
            return res;
        }
        let mut data = std::ptr::null_mut();
        let mut length = 0u32;
        buffer
            .Lock(&raw mut data, None, Some(&raw mut length))
            .ok()?;
        let len = usize::try_from(length).unwrap_or(0);
        let pitch = isize::try_from(format.stride).ok();
        let res = if data.is_null() || len > isize::MAX.unsigned_abs() {
            None
        } else {
            pitch.and_then(|pitch| {
                let first = if pitch < 0 {
                    pitch
                        .unsigned_abs()
                        .checked_mul(usize::try_from(format.height.saturating_sub(1)).ok()?)?
                } else {
                    0
                };
                box_scale_bgra_to_bgr24(
                    std::slice::from_raw_parts(data.cast_const(), len),
                    first,
                    pitch,
                    format,
                    dst_w,
                    dst_h,
                )
            })
        };
        let _ = buffer.Unlock();
        res
    }
}

fn box_scale_bgra_to_bgr24(
    bytes: &[u8],
    first_row: usize,
    pitch: isize,
    format: &VideoFrameFormat,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    let (crop_x, crop_y, src_w, src_h) = format.crop;
    let stride = pitch.unsigned_abs();
    let src_row_bytes = usize::try_from(src_w).ok()?.checked_mul(4)?;
    let left_bytes = usize::try_from(crop_x).ok()?.checked_mul(4)?;
    if stride < usize::try_from(format.width).ok()?.checked_mul(4)? {
        return None;
    }
    let row_at = |row: u32| -> Option<usize> {
        let offset = isize::try_from(row).ok()?.checked_mul(pitch)?;
        first_row
            .checked_add_signed(offset)?
            .checked_add(left_bytes)
    };
    let first = row_at(crop_y)?;
    let last = row_at(crop_y.checked_add(src_h.checked_sub(1)?)?)?;
    bytes.get(first.min(last)..first.max(last).checked_add(src_row_bytes)?)?;

    let out_w = usize::try_from(dst_w).ok()?;
    let out_h = usize::try_from(dst_h).ok()?;
    let src_width = usize::try_from(src_w).ok()?;
    let src_height = usize::try_from(src_h).ok()?;
    let mut out = vec![0u8; out_w.checked_mul(out_h)?.checked_mul(3)?];

    let scale_x = int_to_f64(src_width) / int_to_f64(out_w);
    let scale_y = int_to_f64(src_height) / int_to_f64(out_h);

    let x_ranges: Vec<(usize, usize)> = (0..out_w)
        .map(|dst_x| {
            let x0 =
                float_to_int::<usize, _>((int_to_f64(dst_x) * scale_x).floor()).min(src_width - 1);
            let x1 = float_to_int::<usize, _>((int_to_f64(dst_x + 1) * scale_x).ceil())
                .clamp(x0 + 1, src_width);
            (x0, x1)
        })
        .collect();

    let mut row_starts = Vec::with_capacity(16);
    for dst_y in 0..out_h {
        let y0 =
            float_to_int::<usize, _>((int_to_f64(dst_y) * scale_y).floor()).min(src_height - 1);
        let y1 = float_to_int::<usize, _>((int_to_f64(dst_y + 1) * scale_y).ceil())
            .clamp(y0 + 1, src_height);
        row_starts.clear();
        for src_y in y0..y1 {
            let row_idx = crop_y + u32::try_from(src_y).ok()?;
            row_starts.push(row_at(row_idx)?);
        }
        let row_count = row_starts.len();
        let dst_row = &mut out[dst_y * out_w * 3..(dst_y + 1) * out_w * 3];
        for (dst_x, &(x0, x1)) in x_ranges.iter().enumerate() {
            let mut sum_b = 0u64;
            let mut sum_g = 0u64;
            let mut sum_r = 0u64;
            let count = u64::try_from(row_count * (x1 - x0)).unwrap_or(1);
            for &row_start in &row_starts {
                let row_slice = &bytes[row_start + x0 * 4..row_start + x1 * 4];
                for px in row_slice.as_chunks::<4>().0 {
                    sum_b += u64::from(px[0]);
                    sum_g += u64::from(px[1]);
                    sum_r += u64::from(px[2]);
                }
            }
            let half = count / 2;
            let off = dst_x * 3;
            dst_row[off] = u8::try_from((sum_b + half) / count).unwrap_or(0);
            dst_row[off + 1] = u8::try_from((sum_g + half) / count).unwrap_or(0);
            dst_row[off + 2] = u8::try_from((sum_r + half) / count).unwrap_or(0);
        }
    }
    Some(out)
}

fn encode_bgr24_jpeg(bgr: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let stride = width.checked_mul(3)?;
    // SAFETY: COM is initialized on this thread by MfGuard; all COM pointers are locally owned.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        let mut props = None;
        encoder
            .CreateNewFrame(&raw mut frame, &raw mut props)
            .ok()?;
        let frame = frame?;
        frame.Initialize(props.as_ref()).ok()?;
        frame.SetSize(width, height).ok()?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&raw mut fmt).ok()?;
        if fmt != GUID_WICPixelFormat24bppBGR {
            return None;
        }
        frame.WritePixels(height, stride, bgr).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let mut stat = STATSTG::default();
        stream.Stat(&raw mut stat, STATFLAG_NONAME).ok()?;
        let total = usize::try_from(stat.cbSize).ok()?;
        if total < 2 {
            return None;
        }
        stream.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut out = vec![0u8; total];
        let mut read = 0u32;
        let want = u32::try_from(total).ok()?;
        stream
            .Read(out.as_mut_ptr().cast(), want, Some(&raw mut read))
            .ok()
            .ok()?;
        out.truncate(usize::try_from(read).unwrap_or(0));
        out.starts_with(&[0xff, 0xd8]).then_some(out)
    }
}
