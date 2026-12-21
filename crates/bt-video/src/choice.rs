use bt_core::media::VideoCodec;
use bt_core::settings::{CodecChoice, EncodeDevice};

use crate::{Adapter, Target, VideoOptions};

pub(crate) trait GpuInventory {
    fn adapters(&self) -> Vec<Adapter>;
    fn adapter_showing(&self, target: Target) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Hardware {
        luid: String,
        codec: VideoCodec,
        index: usize,
    },
    Cpu {
        luid: Option<String>,
    },
}

pub(crate) const VENDOR_NVIDIA: u32 = 0x10de;
pub(crate) const VENDOR_AMD: u32 = 0x1002;
pub(crate) const VENDOR_AMD_ALT: u32 = 0x1022;
pub(crate) const VENDOR_INTEL: u32 = 0x8086;
pub(crate) const VENDOR_QUALCOMM: u32 = 0x5143;

const INTEGRATED_VRAM_LIMIT: u64 = 1 << 30;

pub(crate) fn looks_integrated(vendor_id: u32, dedicated_vram: u64) -> bool {
    let apu_vendor = matches!(
        vendor_id,
        VENDOR_INTEL | VENDOR_AMD | VENDOR_AMD_ALT | VENDOR_QUALCOMM
    );
    apu_vendor && dedicated_vram <= INTEGRATED_VRAM_LIMIT
}

pub(crate) fn luid_hex(high: i32, low: u32) -> String {
    format!("{:08X}{:08X}", high.cast_unsigned(), low)
}

pub(crate) fn vendor_label(vendor_id: u32, adapter_name: &str) -> String {
    match vendor_id {
        VENDOR_NVIDIA => "NVIDIA".to_string(),
        VENDOR_AMD | VENDOR_AMD_ALT => "AMD".to_string(),
        VENDOR_INTEL => "Intel".to_string(),
        VENDOR_QUALCOMM => "Qualcomm".to_string(),
        _ => adapter_name
            .split_whitespace()
            .next()
            .unwrap_or("Graphics card")
            .to_string(),
    }
}

#[must_use]
pub fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "H.264",
        VideoCodec::Hevc => "HEVC",
        VideoCodec::Av1 => "AV1",
    }
}

pub(crate) fn hardware_label(vendor: &str, codec: VideoCodec) -> String {
    format!("{vendor} {} (graphics card)", codec_label(codec))
}

pub(crate) fn cpu_label() -> String {
    "H.264 (processor)".to_string()
}

pub(crate) fn encoder_display_name(friendly: &str, vendor: &str, codec: VideoCodec) -> String {
    let trimmed = friendly
        .trim()
        .trim_end_matches("MFT")
        .trim_end()
        .trim_end_matches("Encoder")
        .trim_end();
    if trimmed.is_empty() {
        format!("{vendor} {}", codec_label(codec))
    } else {
        trimmed.to_string()
    }
}

fn codec_order(choice: CodecChoice, primary: Option<&Adapter>) -> Vec<VideoCodec> {
    match choice {
        CodecChoice::H264 => vec![VideoCodec::H264],
        CodecChoice::Hevc => vec![VideoCodec::Hevc, VideoCodec::H264],
        CodecChoice::Av1 => vec![VideoCodec::Av1, VideoCodec::Hevc, VideoCodec::H264],
        CodecChoice::Auto => {
            let has_hevc = primary.is_some_and(|adapter| adapter.has_hardware(VideoCodec::Hevc));
            let has_h264 = primary.is_some_and(|adapter| adapter.has_hardware(VideoCodec::H264));
            if has_hevc || !has_h264 {
                vec![VideoCodec::Hevc, VideoCodec::H264]
            } else {
                vec![VideoCodec::H264, VideoCodec::Hevc]
            }
        }
    }
}

impl Adapter {
    #[must_use]
    pub fn has_hardware(&self, codec: VideoCodec) -> bool {
        self.encoders
            .iter()
            .any(|encoder| encoder.hardware && encoder.codec == codec)
    }

    fn has_any_hardware(&self) -> bool {
        self.encoders.iter().any(|encoder| encoder.hardware)
    }
}

pub(crate) fn primary_adapter(
    adapters: &[Adapter],
    showing: Option<&str>,
    forced: &str,
) -> Option<usize> {
    let forced = forced.trim();
    if !forced.is_empty()
        && let Some(idx) = adapters
            .iter()
            .position(|adapter| adapter.luid.eq_ignore_ascii_case(forced))
    {
        return Some(idx);
    }
    let showing = showing.and_then(|luid| adapters.iter().position(|adapter| adapter.luid == luid));
    let discrete_with_encoder = adapters
        .iter()
        .position(|adapter| !adapter.integrated && adapter.has_any_hardware());
    let any_with_encoder = || adapters.iter().position(super::Adapter::has_any_hardware);
    match showing {
        Some(idx) if adapters[idx].integrated && discrete_with_encoder.is_some() => {
            discrete_with_encoder
        }
        Some(idx) if !adapters[idx].has_any_hardware() => discrete_with_encoder
            .or_else(any_with_encoder)
            .or(Some(idx)),
        Some(idx) => Some(idx),
        None => discrete_with_encoder
            .or_else(any_with_encoder)
            .or(if adapters.is_empty() { None } else { Some(0) }),
    }
}

pub(crate) fn plan(
    adapters: &[Adapter],
    showing: Option<&str>,
    options: &VideoOptions,
) -> Vec<Step> {
    let primary = primary_adapter(adapters, showing, &options.adapter);
    let primary_adapter = primary.map(|idx| &adapters[idx]);
    let cpu_luid = primary_adapter
        .map(|adapter| adapter.luid.clone())
        .or_else(|| showing.map(str::to_string));
    if options.device == EncodeDevice::Cpu {
        return vec![Step::Cpu { luid: cpu_luid }];
    }
    let codecs = codec_order(options.codec, primary_adapter);
    let mut order: Vec<usize> = primary.into_iter().collect();
    let mut others: Vec<usize> = (0..adapters.len())
        .filter(|&idx| Some(idx) != primary)
        .collect();
    others.sort_by_key(|&idx| adapters[idx].integrated);
    order.extend(others);
    let mut steps = Vec::new();
    for idx in order {
        let adapter = &adapters[idx];
        for &codec in &codecs {
            let count = adapter
                .encoders
                .iter()
                .filter(|encoder| encoder.hardware && encoder.codec == codec)
                .count();
            for index in 0..count {
                steps.push(Step::Hardware {
                    luid: adapter.luid.clone(),
                    codec,
                    index,
                });
            }
        }
    }
    if options.device == EncodeDevice::Auto {
        steps.push(Step::Cpu { luid: cpu_luid });
    }
    steps
}
