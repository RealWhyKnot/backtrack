use bt_num::saturate;
use windows::Win32::Media::Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};

use crate::dsp::channels::{SampleKind, StreamFormat};

const EXTENSIBLE_EXTRA: u16 = 22;

pub(crate) fn parse(format: &WAVEFORMATEX) -> Result<StreamFormat, String> {
    let tag = u32::from(format.wFormatTag);
    let bits = format.wBitsPerSample;
    let (float, valid_bits, mask) = if tag == WAVE_FORMAT_EXTENSIBLE {
        if format.cbSize < EXTENSIBLE_EXTRA {
            return Err("extensible audio format is too short".to_string());
        }
        let extensible =
            // SAFETY: `cbSize` covers the WAVEFORMATEXTENSIBLE tail, so the allocation behind `format` includes those fields.
            unsafe { &*std::ptr::from_ref(format).cast::<WAVEFORMATEXTENSIBLE>() };
        let sub = extensible.SubFormat;
        // SAFETY: every member of the Samples union is a u16, so reading wValidBitsPerSample is always defined.
        let valid = unsafe { extensible.Samples.wValidBitsPerSample };
        let float = if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
            true
        } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
            false
        } else {
            return Err(format!("unsupported audio subformat {sub:?}"));
        };
        (
            float,
            if valid == 0 { bits } else { valid },
            extensible.dwChannelMask,
        )
    } else if tag == WAVE_FORMAT_IEEE_FLOAT {
        (true, bits, 0)
    } else if tag == WAVE_FORMAT_PCM {
        (false, bits, 0)
    } else {
        return Err(format!("unsupported audio format tag {tag:#x}"));
    };
    if format.nSamplesPerSec == 0 {
        return Err("audio sample rate is zero".to_string());
    }
    let kind = match (float, bits) {
        (true, 32) => SampleKind::F32,
        (false, 16) => SampleKind::I16,
        (false, 24) => SampleKind::I24,
        (false, 32) => SampleKind::I32,
        _ => {
            return Err(format!(
                "unsupported sample size {bits} bits ({valid_bits} valid)"
            ));
        }
    };
    Ok(StreamFormat {
        rate: format.nSamplesPerSec,
        channels: format.nChannels,
        kind,
        channel_mask: mask,
    })
}

pub(crate) fn float_stereo(rate: u32) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: saturate::<u16, _>(WAVE_FORMAT_IEEE_FLOAT),
        nChannels: 2,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 8,
        nBlockAlign: 8,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

pub(crate) fn pcm16_stereo(rate: u32) -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: saturate::<u16, _>(WAVE_FORMAT_PCM),
        nChannels: 2,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 4,
        nBlockAlign: 4,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}
