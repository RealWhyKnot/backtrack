use std::path::Path;

use bt_num::float_to_int;
use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFSourceReader, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM, MFAudioFormat_Float,
    MFCreateMediaType, MFMediaType_Audio,
};

use super::session::{MfGuard, open_reader};
use crate::media::rebucket;

const MAX_SCAN_STREAMS: u32 = 32;

fn find_audio_stream(reader: &IMFSourceReader, audio_index: u32) -> Option<u32> {
    let mut seen = 0u32;
    for stream_idx in 0..MAX_SCAN_STREAMS {
        // SAFETY: `reader` is a live IMFSourceReader COM object.
        let Ok(native) = (unsafe { reader.GetNativeMediaType(stream_idx, 0) }) else {
            break;
        };
        // SAFETY: `native` is a live IMFMediaType COM object.
        let Ok(major) = (unsafe { native.GetGUID(&MF_MT_MAJOR_TYPE) }) else {
            continue;
        };
        if major == MFMediaType_Audio {
            if seen == audio_index {
                return Some(stream_idx);
            }
            seen += 1;
        }
    }
    None
}

fn audio_params(reader: &IMFSourceReader, stream_idx: u32) -> Option<(usize, usize)> {
    // SAFETY: `reader` is a live IMFSourceReader COM object.
    let media_type = unsafe { reader.GetCurrentMediaType(stream_idx) }.ok()?;
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }.ok()?;
    if subtype != MFAudioFormat_Float {
        return None;
    }
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    let channels = unsafe { media_type.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }.ok()?;
    // SAFETY: `media_type` is a live IMFMediaType COM object.
    let rate = unsafe { media_type.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }.ok()?;
    if channels == 0 || rate == 0 {
        return None;
    }
    let channels = usize::try_from(channels).ok()?;
    let block_frames = usize::try_from((rate / 100).max(1)).ok()?;
    Some((channels, block_frames))
}

fn float_channels(channels: usize) -> f32 {
    let clamped = u16::try_from(channels.clamp(1, 64)).unwrap_or(1);
    f32::from(clamped)
}

fn peak_to_u16(peak: f32) -> u16 {
    float_to_int::<u16, _>((peak.clamp(0.0, 1.0) * 32768.0).clamp(0.0, 65535.0))
}

struct PeakAccum {
    channels: usize,
    inv_channels: f32,
    block_frames: usize,
    block_max: f32,
    in_block: usize,
    blocks: Vec<u16>,
}

impl PeakAccum {
    fn new(channels: usize, block_frames: usize) -> Self {
        Self {
            channels,
            inv_channels: 1.0_f32 / float_channels(channels),
            block_frames,
            block_max: 0.0,
            in_block: 0,
            blocks: Vec::new(),
        }
    }

    fn set_format(&mut self, channels: usize, block_frames: usize) {
        self.channels = channels;
        self.inv_channels = 1.0_f32 / float_channels(channels);
        self.block_frames = block_frames;
    }

    fn push_sample(&mut self, sample: &IMFSample) -> Option<()> {
        let frame_bytes = self.channels.checked_mul(4)?;
        // SAFETY: buffer stays locked while reading its checked byte length.
        unsafe {
            let buffer = sample.ConvertToContiguousBuffer().ok()?;
            let mut data = std::ptr::null_mut();
            let mut length = 0u32;
            buffer
                .Lock(&raw mut data, None, Some(&raw mut length))
                .ok()?;
            let len = usize::try_from(length).unwrap_or(0);
            let ok = if len == 0 {
                true
            } else if data.is_null()
                || len > isize::MAX.unsigned_abs()
                || !len.is_multiple_of(frame_bytes)
            {
                false
            } else {
                let bytes = std::slice::from_raw_parts(data.cast_const(), len);
                for frame in bytes.chunks_exact(frame_bytes) {
                    let mono = if self.channels == 2 {
                        let left = f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
                        let right = f32::from_le_bytes([frame[4], frame[5], frame[6], frame[7]]);
                        f32::midpoint(left, right)
                    } else if self.channels == 1 {
                        f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]])
                    } else {
                        let mut sum = 0.0_f32;
                        for sample_bytes in frame.as_chunks::<4>().0 {
                            sum += f32::from_le_bytes(*sample_bytes);
                        }
                        sum * self.inv_channels
                    };
                    self.block_max = self.block_max.max(mono.abs());
                    self.in_block += 1;
                    if self.in_block == self.block_frames {
                        self.blocks.push(peak_to_u16(self.block_max));
                        self.block_max = 0.0;
                        self.in_block = 0;
                    }
                }
                true
            };
            let _ = buffer.Unlock();
            ok.then_some(())
        }
    }

    fn finish(mut self, buckets: usize) -> Vec<f32> {
        if self.in_block > 0 {
            self.blocks.push(peak_to_u16(self.block_max));
        }
        rebucket(&self.blocks, buckets)
    }
}

pub(crate) fn peaks_native(path: &Path, audio_index: u32, buckets: usize) -> Option<Vec<f32>> {
    if buckets == 0 {
        return Some(Vec::new());
    }
    let _guard = MfGuard::start()?;
    let reader = open_reader(path, false)?;
    let all_streams = MF_SOURCE_READER_ALL_STREAMS.0.cast_unsigned();
    // SAFETY: `reader` is a live IMFSourceReader COM object.
    unsafe { reader.SetStreamSelection(all_streams, false) }.ok()?;
    let stream_idx = find_audio_stream(&reader, audio_index)?;
    // SAFETY: `reader` is a live IMFSourceReader COM object.
    unsafe { reader.SetStreamSelection(stream_idx, true) }.ok()?;
    // SAFETY: creates and configures a new IMFMediaType on this MF thread.
    let out_type = unsafe {
        let media_type = MFCreateMediaType().ok()?;
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .ok()?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)
            .ok()?;
        media_type
    };
    // SAFETY: `reader` and `out_type` are valid COM objects.
    unsafe { reader.SetCurrentMediaType(stream_idx, None, &out_type) }.ok()?;
    let (channels, block_frames) = audio_params(&reader, stream_idx)?;
    let mut accum = PeakAccum::new(channels, block_frames);

    loop {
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
            let (next_ch, next_block) = audio_params(&reader, stream_idx)?;
            accum.set_format(next_ch, next_block);
        }
        if let Some(sample) = sample {
            accum.push_sample(&sample)?;
        }
        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0.cast_unsigned()) != 0 {
            break;
        }
    }
    Some(accum.finish(buckets))
}
