use std::path::Path;

use bt_core::settings::{EncodeDevice, Quality};
use bt_num::float_to_int;

use super::strings;
use crate::{ExportEncoder, OutCodec, Output};

pub(super) const AUDIO_KBPS: u32 = 160;
const SIZE_SHARE: f64 = 0.96;
const HARDWARE_SHARE: u64 = 94;
const MIN_VIDEO_KBPS: f64 = 150.0;
const MAX_VIDEO_KBPS: f64 = 150_000.0;

fn codec_name(codec: OutCodec) -> &'static str {
    match codec {
        OutCodec::H264 => "H.264",
        OutCodec::Hevc => "HEVC",
        OutCodec::Av1 => "AV1",
    }
}

pub(crate) fn export_encoder(
    output: &Output,
    encoders: &[ExportEncoder],
) -> Result<Option<ExportEncoder>, String> {
    output
        .format
        .video_codec(output.codec)
        .map(|codec| pick_encoder(codec, output.device, encoders))
        .transpose()
}

pub(crate) fn pick_encoder(
    codec: OutCodec,
    device: EncodeDevice,
    encoders: &[ExportEncoder],
) -> Result<ExportEncoder, String> {
    let gpu = encoders
        .iter()
        .find(|enc| enc.hardware && enc.codec == codec);
    let cpu = encoders
        .iter()
        .find(|enc| !enc.hardware && enc.codec == codec);
    let name = codec_name(codec);
    match device {
        EncodeDevice::Auto => gpu
            .or(cpu)
            .ok_or_else(|| format!("No {name} encoder works on this PC.")),
        EncodeDevice::Gpu => {
            gpu.ok_or_else(|| format!("No graphics card encoder for {name} works on this PC."))
        }
        EncodeDevice::Cpu => {
            cpu.ok_or_else(|| format!("The processor encoder for {name} isn't in this ffmpeg."))
        }
    }
    .cloned()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum RateControl {
    Quality(Quality),
    Bitrate(u32),
}

fn level(quality: Quality) -> usize {
    match quality {
        Quality::Low => 0,
        Quality::Medium => 1,
        Quality::High => 2,
        Quality::Ultra => 3,
    }
}

pub(crate) fn bitrates(target_mb: f64, total: f64, has_audio: bool) -> Result<(u32, u32), String> {
    let total_kbps = target_mb * 8000.0 * SIZE_SHARE / total.max(0.001);
    let audio = match (has_audio, total_kbps) {
        (false, _) => 0,
        (true, kbps) if kbps >= 2000.0 => 128,
        (true, kbps) if kbps >= 600.0 => 96,
        _ => 64,
    };
    let video = total_kbps - f64::from(audio);
    if video < MIN_VIDEO_KBPS {
        return Err(
            "The size limit is too small for a clip this long. Raise the limit or shorten the clip.".into(),
        );
    }
    Ok((
        float_to_int::<u32, _>(video.min(MAX_VIDEO_KBPS).floor()),
        audio,
    ))
}

pub(super) fn rate_control(
    output: &Output,
    total: f64,
    has_audio: bool,
) -> Result<(RateControl, u32), String> {
    match output.target_mb {
        Some(mb) => {
            let (video, audio) = bitrates(mb, total, has_audio)?;
            Ok((RateControl::Bitrate(video), audio))
        }
        None => Ok((RateControl::Quality(output.quality), AUDIO_KBPS)),
    }
}

pub(super) fn two_pass(encoder: &ExportEncoder, rate: RateControl) -> bool {
    matches!(rate, RateControl::Bitrate(_))
        && matches!(encoder.name.as_str(), "libx264" | "libx265")
}

fn pick(table: [u32; 4], quality: Quality) -> String {
    table[level(quality)].to_string()
}

fn software_rate(name: &str, rate: RateControl) -> Option<Vec<String>> {
    let (preset, crf) = match name {
        "libx264" => ("medium", [28, 23, 20, 17]),
        "libx265" => ("medium", [30, 26, 23, 20]),
        "libsvtav1" => ("8", [40, 34, 30, 25]),
        _ => return None,
    };
    let mut args = strings(["-preset", preset]);
    match rate {
        RateControl::Quality(quality) => args.extend(["-crf".to_string(), pick(crf, quality)]),
        RateControl::Bitrate(kbps) => args.extend(["-b:v".to_string(), format!("{kbps}k")]),
    }
    if name == "libx264" {
        args.extend(strings(["-profile:v", "high"]));
    }
    Some(args)
}

fn hardware_rate(encoder: &ExportEncoder, rate: RateControl) -> Vec<String> {
    let family = encoder.name.rsplit('_').next().unwrap_or("");
    match rate {
        RateControl::Quality(quality) => {
            let table = match encoder.codec {
                OutCodec::H264 => [30, 25, 22, 19],
                OutCodec::Hevc => [31, 27, 24, 21],
                OutCodec::Av1 => [38, 33, 29, 25],
            };
            let level_val = pick(table, quality);
            match family {
                "nvenc" => {
                    let mut args = strings(["-preset", "p5", "-tune", "hq", "-rc", "vbr", "-cq"]);
                    args.push(level_val);
                    args.extend(strings(["-b:v", "0"]));
                    args
                }
                "amf" => {
                    let mut args = strings(["-quality", "quality", "-rc", "cqp"]);
                    args.extend([
                        "-qp_i".to_string(),
                        level_val.clone(),
                        "-qp_p".into(),
                        level_val.clone(),
                    ]);
                    if encoder.codec == OutCodec::H264 {
                        args.extend(["-qp_b".to_string(), level_val]);
                    }
                    args
                }
                _ => {
                    let mut args = strings(["-preset", "medium", "-global_quality"]);
                    args.push(level_val);
                    args
                }
            }
        }
        RateControl::Bitrate(kbps) => {
            let rate_str = format!("{}k", (u64::from(kbps) * HARDWARE_SHARE / 100).max(1));
            let mut args = match family {
                "nvenc" => strings([
                    "-preset",
                    "p5",
                    "-tune",
                    "hq",
                    "-rc",
                    "cbr",
                    "-multipass",
                    "qres",
                ]),
                "amf" => strings(["-quality", "quality", "-rc", "cbr"]),
                _ => strings(["-preset", "medium"]),
            };
            args.extend([
                "-b:v".to_string(),
                rate_str.clone(),
                "-maxrate".into(),
                rate_str.clone(),
                "-bufsize".into(),
                rate_str,
            ]);
            args
        }
    }
}

pub(super) fn encoder_args(
    encoder: &ExportEncoder,
    rate: RateControl,
    pass: Option<(u32, &Path)>,
) -> Vec<String> {
    let name = encoder.name.as_str();
    let mut args = vec!["-c:v".to_string(), name.to_string()];
    args.extend(software_rate(name, rate).unwrap_or_else(|| hardware_rate(encoder, rate)));
    if encoder.codec == OutCodec::Hevc {
        args.extend(strings(["-tag:v", "hvc1"]));
    }
    if name == "libx265" {
        args.extend(strings(["-x265-params", "log-level=error"]));
    }
    if let Some((pass_num, log)) = pass {
        let stats = if name == "libx265" {
            "-x265-stats"
        } else {
            "-passlogfile"
        };
        args.extend([
            "-pass".to_string(),
            pass_num.to_string(),
            stats.into(),
            log.to_string_lossy().into_owned(),
        ]);
    }
    args
}
