use bt_core::media::{AudioCodec, AudioConfig};
use bt_num::saturate;

use crate::timeline::OUTPUT_RATE;

pub(crate) const SUPPORTED_KBPS: [u32; 4] = [96, 128, 160, 192];

pub(crate) struct AacFrame<'buf> {
    pub pts: i64,
    pub duration: u32,
    pub data: &'buf [u8],
}

pub(crate) trait AacEncode: Send {
    fn config(&self) -> AudioConfig;
    fn encode(
        &mut self,
        pcm: &[i16],
        pts: i64,
        out: &mut dyn FnMut(AacFrame<'_>),
    ) -> Result<(), String>;
    fn finish(&mut self, out: &mut dyn FnMut(AacFrame<'_>)) -> Result<(), String>;
}

pub(crate) fn nearest_supported_kbps(kbps: u32) -> u32 {
    *SUPPORTED_KBPS
        .iter()
        .min_by_key(|candidate| candidate.abs_diff(kbps))
        .unwrap_or(&160)
}

pub(crate) fn audio_specific_config(sample_rate: u32, channels: u16) -> Vec<u8> {
    const RATES: [u32; 13] = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8_000, 7_350,
    ];
    let index = saturate::<u16, _>(
        RATES
            .iter()
            .position(|rate| *rate == sample_rate)
            .unwrap_or(3),
    );
    let aac_lc = 2u16;
    let bits = (aac_lc << 11) | (index << 7) | ((channels & 0xF) << 3);
    bits.to_be_bytes().to_vec()
}

pub(crate) fn aac_config(bitrate_kbps: u32, codec_private: Vec<u8>) -> AudioConfig {
    AudioConfig {
        codec: AudioCodec::Aac,
        sample_rate: OUTPUT_RATE,
        channels: 2,
        bitrate: bitrate_kbps * 1000,
        timescale: OUTPUT_RATE,
        codec_private,
    }
}
