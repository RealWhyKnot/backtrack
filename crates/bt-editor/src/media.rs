use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bt_num::{float_to_int, saturate};
use serde_json::Value;

use crate::media_cache::{PART_SEQ, PREVIEW_CACHE, cache_key, prune_cache, source_stamp, touch};
use crate::proc::{
    Progress, QUIET, RunError, background_command, command, output, progress_head, run, thread_cap,
};
use crate::turn::{Turn, take_turn};
use crate::{AudioStreamInfo, Ffmpeg, MediaInfo, Playback};

const PROBE_TIMEOUT: Duration = Duration::from_secs(60);
const THUMB_TIMEOUT: Duration = Duration::from_secs(60);
const PEAK_TIMEOUT: Duration = Duration::from_secs(120);
const PEAK_RATE: u32 = 8000;
const PEAK_BLOCK: usize = 80;
const PROXY_HEIGHT: u32 = 720;

pub(crate) fn probe_native(path: &Path) -> Option<MediaInfo> {
    let mp4 = bt_mux::probe_mp4(path).ok()??;
    let fps = source_fps(mp4.avg_fps, mp4.declared_fps);
    let audio = mp4
        .audio
        .into_iter()
        .enumerate()
        .map(|(idx, stream)| AudioStreamInfo {
            index: saturate::<u32, _>(idx),
            codec: stream.codec,
            channels: stream.channels,
            sample_rate: stream.sample_rate,
            title: stream.title,
        })
        .collect();
    Some(MediaInfo {
        path: path.to_path_buf(),
        container: container_name("mp4", path),
        size: mp4.size,
        duration: mp4.duration,
        width: mp4.width,
        height: mp4.height,
        fps,
        video_codec: mp4.video_codec,
        pixel_format: mp4.pixel_format,
        audio,
    })
}

pub(crate) fn probe(ff: &Ffmpeg, path: &Path) -> Result<MediaInfo, String> {
    let meta = std::fs::metadata(path).map_err(|err| {
        tracing::debug!("metadata for {}: {err}", path.display());
        "The file isn't there anymore.".to_string()
    })?;
    if let Some(info) = probe_native(path) {
        return Ok(info);
    }
    let json = output(
        command(&ff.ffprobe)
            .args([
                "-v",
                "error",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(path),
        Some(PROBE_TIMEOUT),
    )
    .map_err(|err| {
        tracing::debug!("ffprobe {}: {err}", path.display());
        "This file couldn't be read as a video.".to_string()
    })?;
    parse_probe(&String::from_utf8_lossy(&json), path, meta.len())
}

fn number(val: &Value) -> Option<f64> {
    match val {
        Value::Number(num) => num.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn rate(val: &Value) -> f64 {
    let Some(text) = val.as_str() else {
        return 0.0;
    };
    let value = match text.split_once('/') {
        Some((num_str, den_str)) => match (num_str.parse::<f64>(), den_str.parse::<f64>()) {
            (Ok(num), Ok(den)) if den > 0.0 => num / den,
            _ => 0.0,
        },
        None => text.parse().unwrap_or(0.0),
    };
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn container_name(format_name: &str, path: &Path) -> String {
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let names: Vec<&str> = format_name.split(',').collect();
    if names.contains(&"mp4") || names.contains(&"mov") {
        return match ext.as_str() {
            "mov" => "mov",
            "m4v" => "m4v",
            _ => "mp4",
        }
        .into();
    }
    if names.contains(&"matroska") || names.contains(&"webm") {
        return if ext == "webm" { "webm" } else { "mkv" }.into();
    }
    match names.first().copied().unwrap_or("") {
        "mpegts" => "ts".into(),
        other => other.into(),
    }
}

fn is_generic_handler(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.is_empty()
        || lower.contains("handler")
        || lower.contains("media")
        || lower.contains("produced by")
}

fn rotation(video: &Value) -> i64 {
    let side = video["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|entry| number(&entry["rotation"]));
    let degrees = side
        .or_else(|| number(&video["tags"]["rotate"]))
        .unwrap_or(0.0);
    if !degrees.is_finite() {
        return 0;
    }
    (float_to_int::<i64, _>((degrees / 90.0).round()) * 90).rem_euclid(360)
}

const STANDARD_RATES: [f64; 11] = [
    24.0, 25.0, 30.0, 48.0, 50.0, 60.0, 90.0, 100.0, 120.0, 144.0, 240.0,
];

fn standard(fps: f64) -> bool {
    STANDARD_RATES
        .iter()
        .any(|&base| (fps - base).abs() < 0.01 || (fps - base * 1000.0 / 1001.0).abs() < 0.01)
}

pub(crate) fn source_fps(average: f64, declared: f64) -> f64 {
    let average = if average > 0.0 && average <= 1000.0 {
        average
    } else {
        0.0
    };
    if standard(declared) && (average == 0.0 || (declared * 0.4..declared).contains(&average)) {
        return declared;
    }
    if average > 0.0 { average } else { declared }
}

pub(crate) fn parse_probe(json: &str, path: &Path, size: u64) -> Result<MediaInfo, String> {
    let root: Value = serde_json::from_str(json).map_err(|err| {
        tracing::debug!("ffprobe output for {}: {err}", path.display());
        "This file couldn't be read as a video.".to_string()
    })?;
    let format = &root["format"];
    let streams = root["streams"].as_array().cloned().unwrap_or_default();
    let video = streams.iter().find(|stream| {
        stream["codec_type"] == "video"
            && stream["disposition"]["attached_pic"].as_i64().unwrap_or(0) == 0
    });
    let Some(video) = video else {
        return Err("This file has no video.".into());
    };
    let duration = number(&format["duration"])
        .or_else(|| number(&video["duration"]))
        .filter(|dur| dur.is_finite() && *dur > 0.0)
        .unwrap_or(0.0);
    let fps = source_fps(rate(&video["avg_frame_rate"]), rate(&video["r_frame_rate"]));
    let audio = streams
        .iter()
        .filter(|stream| stream["codec_type"] == "audio")
        .enumerate()
        .map(|(idx, stream)| {
            let tags = &stream["tags"];
            let title = tags["title"]
                .as_str()
                .map(str::trim)
                .filter(|txt| !txt.is_empty())
                .or_else(|| {
                    tags["handler_name"]
                        .as_str()
                        .map(str::trim)
                        .filter(|txt| !is_generic_handler(txt))
                })
                .unwrap_or("")
                .to_string();
            AudioStreamInfo {
                index: saturate::<u32, _>(idx),
                codec: stream["codec_name"].as_str().unwrap_or("").into(),
                channels: saturate::<u32, _>(stream["channels"].as_u64().unwrap_or(0)),
                sample_rate: float_to_int::<u32, _>(number(&stream["sample_rate"]).unwrap_or(0.0)),
                title,
            }
        })
        .collect();
    let stored = (
        saturate::<u32, _>(video["width"].as_u64().unwrap_or(0)),
        saturate::<u32, _>(video["height"].as_u64().unwrap_or(0)),
    );
    let (width, height) = match rotation(video) {
        90 | 270 => (stored.1, stored.0),
        _ => stored,
    };
    Ok(MediaInfo {
        path: path.to_path_buf(),
        container: container_name(format["format_name"].as_str().unwrap_or(""), path),
        size: number(&format["size"]).map_or(size, float_to_int::<u64, _>),
        duration,
        width,
        height,
        fps,
        video_codec: video["codec_name"].as_str().unwrap_or("").into(),
        pixel_format: video["pix_fmt"].as_str().unwrap_or("").into(),
        audio,
    })
}

fn web_video(info: &MediaInfo) -> bool {
    let eight_bit = matches!(
        info.pixel_format.as_str(),
        "" | "yuv420p" | "yuvj420p" | "nv12"
    );
    let ten_bit = info.pixel_format == "yuv420p10le";
    match info.video_codec.as_str() {
        "h264" => eight_bit,
        "vp9" | "av1" => eight_bit || ten_bit,
        _ => false,
    }
}

pub(crate) fn mp4_audio(codec: &str) -> bool {
    matches!(codec, "aac" | "mp3" | "opus")
}

pub(crate) fn playback_for(info: &MediaInfo) -> Playback {
    let audio_ok = |ok: fn(&str) -> bool| info.audio.iter().all(|stream| ok(&stream.codec));
    let video_ok = web_video(info);
    match info.container.as_str() {
        "mp4" | "m4v" if video_ok && audio_ok(mp4_audio) => Playback::Direct,
        "webm"
            if matches!(info.video_codec.as_str(), "vp8" | "vp9" | "av1")
                && audio_ok(|codec| matches!(codec, "opus" | "vorbis")) =>
        {
            Playback::Direct
        }
        _ if video_ok => Playback::Remux,
        _ => Playback::Proxy,
    }
}

pub(crate) fn preview_args(info: &MediaInfo, kind: Playback, part: &Path) -> Vec<String> {
    let mut args = progress_head();
    if kind != Playback::Remux {
        args.extend(["-hwaccel", "auto"].map(String::from));
    }
    args.extend(thread_cap());
    args.push("-i".into());
    args.push(info.path.to_string_lossy().into_owned());
    args.extend(["-map", "0:v:0", "-map", "0:a?", "-sn", "-dn"].map(String::from));
    if kind == Playback::Remux {
        args.extend(["-c:v", "copy"].map(String::from));
        if info.audio.iter().all(|stream| mp4_audio(&stream.codec)) {
            args.extend(["-c:a", "copy"].map(String::from));
        } else {
            args.extend(["-c:a", "aac", "-b:a", "160k"].map(String::from));
        }
    } else {
        args.push("-vf".into());
        args.push(format!(
            "scale=-2:'max(2,trunc(min({PROXY_HEIGHT},ih)/2)*2)':flags=bicubic,format=yuv420p"
        ));
        args.extend(
            [
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "23",
                "-force_key_frames",
                "expr:gte(t,n_forced*1)",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                "-ac",
                "2",
            ]
            .map(String::from),
        );
    }
    args.extend(thread_cap());
    args.extend(["-movflags", "+faststart", "-f", "mp4"].map(String::from));
    args.push(part.to_string_lossy().into_owned());
    args
}

pub(crate) fn prepare_preview(
    ff: &Ffmpeg,
    info: &MediaInfo,
    cache_dir: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let kind = playback_for(info);
    if kind == Playback::Direct {
        progress(1.0);
        return Ok(info.path.clone());
    }
    let stamp = source_stamp(&info.path)?;
    let key = cache_key(&stamp, &format!("preview-v1:{kind:?}"));
    let target = cache_dir.join(format!("{key}.mp4"));
    if target.is_file() {
        touch(&target);
        progress(1.0);
        return Ok(target);
    }
    std::fs::create_dir_all(cache_dir)
        .map_err(|err| format!("Couldn't create the preview folder: {err}"))?;
    let busy = match take_turn(&target, progress, cancel)? {
        Turn::Ready => {
            stamp.verify()?;
            touch(&target);
            progress(1.0);
            return Ok(target);
        }
        Turn::Mine(busy) => busy,
    };
    let part = target.with_extension(format!(
        "{}-{}.part",
        std::process::id(),
        PART_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let report = |frac: f64| {
        busy.report(frac);
        progress(frac);
    };
    let mut tracker = Progress::new(info.duration, &report);
    let result = run(
        background_command(&ff.exe).args(preview_args(info, kind, &part)),
        Some(cancel),
        None,
        |chunk| tracker.feed(chunk),
    )
    .map_err(String::from)
    .and_then(|()| stamp.verify().map_err(String::from))
    .and_then(|()| match std::fs::rename(&part, &target) {
        Ok(()) => Ok(()),
        Err(_) if target.is_file() => {
            let _ = std::fs::remove_file(&part);
            Ok(())
        }
        Err(err) => Err(format!("Couldn't save the preview: {err}")),
    });
    match result {
        Ok(()) => {
            prune_cache(cache_dir, PREVIEW_CACHE, Some(&target), usize::MAX);
            progress(1.0);
            Ok(target)
        }
        Err(err) => {
            let _ = std::fs::remove_file(&part);
            Err(err)
        }
    }
}

pub(crate) fn peaks_native(path: &Path, audio_index: u32, buckets: usize) -> Option<Vec<f32>> {
    if buckets == 0 {
        return Some(Vec::new());
    }
    if !path.is_file() {
        return None;
    }
    crate::win_media::peaks_native(path, audio_index, buckets)
}

pub(crate) fn peaks(
    ff: &Ffmpeg,
    path: &Path,
    audio_index: u32,
    buckets: usize,
) -> Result<Vec<f32>, String> {
    if buckets == 0 {
        return Ok(Vec::new());
    }
    if let Some(native) = peaks_native(path, audio_index, buckets) {
        return Ok(native);
    }
    let mut blocks: Vec<u16> = Vec::new();
    let mut block_max = 0u16;
    let mut in_block = 0usize;
    let mut carry: Option<u8> = None;
    let mut take = |sample: i16| {
        block_max = block_max.max(sample.unsigned_abs());
        in_block += 1;
        if in_block == PEAK_BLOCK {
            blocks.push(block_max);
            block_max = 0;
            in_block = 0;
        }
    };
    let result = run(
        background_command(&ff.exe)
            .args(QUIET)
            .args(thread_cap())
            .arg("-i")
            .arg(path)
            .args([
                "-map",
                &format!("0:a:{audio_index}"),
                "-vn",
                "-sn",
                "-dn",
                "-ac",
                "1",
                "-ar",
            ])
            .arg(PEAK_RATE.to_string())
            .args(["-c:a", "pcm_s16le", "-f", "s16le", "-"]),
        None,
        Some(PEAK_TIMEOUT),
        |chunk| {
            let mut bytes = chunk;
            if let Some(lo) = carry.take()
                && let Some((&hi, rest)) = bytes.split_first()
            {
                take(i16::from_le_bytes([lo, hi]));
                bytes = rest;
            }
            let (pairs, rest) = bytes.as_chunks::<2>();
            if let [last] = rest {
                carry = Some(*last);
            }
            for pair in pairs {
                take(i16::from_le_bytes(*pair));
            }
        },
    );
    if in_block > 0 {
        blocks.push(block_max);
    }
    match result {
        Ok(()) => Ok(rebucket(&blocks, buckets)),
        Err(RunError::Failed { stderr, .. }) if stderr.contains("matches no streams") => {
            Err("That audio track isn't in the file.".into())
        }
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn rebucket(blocks: &[u16], buckets: usize) -> Vec<f32> {
    let total = blocks.len();
    if total == 0 {
        return vec![0.0; buckets];
    }
    (0..buckets)
        .map(|bucket_idx| {
            let lo = (bucket_idx * total / buckets).min(total - 1);
            let hi = ((bucket_idx + 1) * total / buckets).clamp(lo + 1, total);
            let peak = blocks[lo..hi].iter().copied().max().unwrap_or(0);
            (f32::from(peak) / 32768.0).min(1.0)
        })
        .collect()
}

pub(crate) fn grab_command(ff: &Ffmpeg, path: &Path, at: f64, width: u32) -> Command {
    let mut cmd = background_command(&ff.exe);
    cmd.args(QUIET)
        .args(thread_cap())
        .arg("-ss")
        .arg(format!("{at:.3}"))
        .arg("-i")
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-an",
            "-sn",
            "-dn",
            "-vf",
        ])
        .arg(format!(
            "scale={width}:-2:flags=bicubic:out_range=pc,format=yuvj420p"
        ))
        .args(thread_cap())
        .args(["-c:v", "mjpeg", "-q:v", "3", "-f", "image2pipe", "-"]);
    cmd
}

fn grab(ff: &Ffmpeg, path: &Path, at: f64, width: u32) -> Result<Vec<u8>, String> {
    output(&mut grab_command(ff, path, at, width), Some(THUMB_TIMEOUT))
}

fn normalize_thumb_args(at: f64, width: u32) -> (f64, u32) {
    let width = if width == 0 {
        320
    } else {
        width.clamp(16, 7680) & !1
    };
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    (at, width)
}

pub(crate) fn thumbnail_native(path: &Path, at: f64, width: u32) -> Option<Vec<u8>> {
    if !path.is_file() {
        return None;
    }
    let (at, width) = normalize_thumb_args(at, width);
    crate::win_media::thumbnail_native(path, at, width)
}

pub(crate) fn thumbnail(ff: &Ffmpeg, path: &Path, at: f64, width: u32) -> Result<Vec<u8>, String> {
    if !path.is_file() {
        return Err("The file isn't there anymore.".into());
    }
    let (at, width) = normalize_thumb_args(at, width);
    if let Some(jpeg) = crate::win_media::thumbnail_native(path, at, width) {
        return Ok(jpeg);
    }
    let is_jpeg = |bytes: &Vec<u8>| bytes.starts_with(&[0xff, 0xd8]);
    let first = grab(ff, path, at, width);
    if let Ok(jpeg) = &first
        && is_jpeg(jpeg)
    {
        return first;
    }
    if at > 0.0
        && let Ok(jpeg) = grab(ff, path, 0.0, width)
        && is_jpeg(&jpeg)
    {
        return Ok(jpeg);
    }
    Err("Couldn't get a picture from this video.".into())
}
