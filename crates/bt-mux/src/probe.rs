use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::Path;

use bt_num::{float_to_int, int_to_f64};

use crate::boxes::{Cursor, FourCc, children, find, find_path};
use crate::read::{asc_rate, parse_esds, read_moov, track_names};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioProbe {
    pub codec: String,
    pub channels: u32,
    pub sample_rate: u32,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mp4Probe {
    pub size: u64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub rotation: i64,
    pub avg_fps: f64,
    pub declared_fps: f64,
    pub video_codec: String,
    pub pixel_format: String,
    pub audio: Vec<AudioProbe>,
}

struct VideoSummary {
    width: u32,
    height: u32,
    rotation: i64,
    avg_fps: f64,
    declared_fps: f64,
    codec: String,
    pixel_format: String,
    duration: f64,
}

enum TrackItem {
    Skip,
    Video(VideoSummary),
    Audio(AudioProbe),
    Unsupported,
}

fn parse_track_box(
    trak: &[u8],
    max_track_duration: &mut f64,
    has_video: bool,
) -> io::Result<TrackItem> {
    let Some(mdia) = find(trak, *b"mdia")? else {
        return Ok(TrackItem::Skip);
    };
    let Some(header) = find(mdia, *b"mdhd")? else {
        return Ok(TrackItem::Skip);
    };
    let (track_ts, track_dur) = parse_timescale_duration(header)?;
    if track_ts == 0 {
        return Ok(TrackItem::Skip);
    }
    let media_duration = int_to_f64(track_dur) / f64::from(track_ts);
    *max_track_duration = max_track_duration.max(media_duration);
    let hdlr = find(mdia, *b"hdlr")?.unwrap_or_default();
    let handler: FourCc = hdlr
        .get(8..12)
        .and_then(|slice| slice.try_into().ok())
        .unwrap_or_default();
    let Some(stbl) = find_path(mdia, &[b"minf", b"stbl"])? else {
        return Ok(TrackItem::Skip);
    };
    let Some(stsd) = find(stbl, *b"stsd")? else {
        return Ok(TrackItem::Skip);
    };
    let Some((format, entry)) = first_sample_entry(stsd)? else {
        return Ok(TrackItem::Skip);
    };

    if &handler == b"vide" {
        if has_video {
            return Ok(TrackItem::Skip);
        }
        return Ok(
            match parse_video_track(trak, stbl, format, entry, track_ts, media_duration)? {
                Some(summary) => TrackItem::Video(summary),
                None => TrackItem::Unsupported,
            },
        );
    }
    if &handler == b"soun" {
        let names = track_names(trak, hdlr)?;
        return Ok(
            match parse_audio_track(format, entry, &names.udta, &names.hdlr)? {
                Some(stream) => TrackItem::Audio(stream),
                None => TrackItem::Unsupported,
            },
        );
    }
    Ok(TrackItem::Skip)
}

pub fn probe_mp4(path: &Path) -> io::Result<Option<Mp4Probe>> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let moov = match read_moov(&mut file) {
        Ok(moov) => moov,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::InvalidData
                    | io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::Unsupported
            ) =>
        {
            return Ok(None);
        }
        Err(err) => return Err(err),
    };
    if find(&moov, *b"mvex")?.is_some() {
        return Ok(None);
    }
    let Some(mvhd) = find(&moov, *b"mvhd")? else {
        return Ok(None);
    };
    let (movie_ts, movie_duration) = parse_timescale_duration(mvhd)?;
    let mut duration = if movie_ts > 0 {
        int_to_f64(movie_duration) / f64::from(movie_ts)
    } else {
        0.0
    };

    let mut video: Option<VideoSummary> = None;
    let mut audio = Vec::new();
    let mut max_track_duration = 0.0_f64;

    for child in children(&moov) {
        let (kind, trak) = child?;
        if &kind != b"trak" {
            continue;
        }
        match parse_track_box(trak, &mut max_track_duration, video.is_some())? {
            TrackItem::Skip => {}
            TrackItem::Video(summary) => video = Some(summary),
            TrackItem::Audio(stream) => audio.push(stream),
            TrackItem::Unsupported => return Ok(None),
        }
    }

    let Some(video) = video else {
        return Ok(None);
    };
    if duration <= 0.0 {
        duration = max_track_duration.max(video.duration);
    }
    if duration <= 0.0 || !duration.is_finite() {
        return Ok(None);
    }
    let (width, height) = match video.rotation {
        90 | 270 => (video.height, video.width),
        _ => (video.width, video.height),
    };
    Ok(Some(Mp4Probe {
        size,
        duration,
        width,
        height,
        rotation: video.rotation,
        avg_fps: video.avg_fps,
        declared_fps: video.declared_fps,
        video_codec: video.codec,
        pixel_format: video.pixel_format,
        audio,
    }))
}

fn parse_timescale_duration(body: &[u8]) -> io::Result<(u32, u64)> {
    let mut cursor = Cursor::new(body);
    let (version, _) = cursor.full_header()?;
    if version == 1 {
        cursor.skip(16)?;
        Ok((cursor.u32()?, cursor.u64()?))
    } else {
        cursor.skip(8)?;
        Ok((cursor.u32()?, u64::from(cursor.u32()?)))
    }
}

fn first_sample_entry(stsd: &[u8]) -> io::Result<Option<(FourCc, &[u8])>> {
    let mut cursor = Cursor::new(stsd);
    cursor.full_header()?;
    cursor.u32()?;
    match children(cursor.remaining()).next() {
        Some(item) => Ok(Some(item?)),
        None => Ok(None),
    }
}

fn tkhd_rotation(trak: &[u8]) -> io::Result<i64> {
    let Some(tkhd) = find(trak, *b"tkhd")? else {
        return Ok(0);
    };
    let mut cursor = Cursor::new(tkhd);
    let (version, _) = cursor.full_header()?;
    cursor.skip(if version == 1 { 48 } else { 36 })?;
    let mat_a = cursor.i32()?;
    let mat_b = cursor.i32()?;
    let degrees = (-f64::from(mat_b)).atan2(f64::from(mat_a)).to_degrees();
    if !degrees.is_finite() {
        return Ok(0);
    }
    Ok((float_to_int::<i64, _>((degrees / 90.0).round()) * 90).rem_euclid(360))
}

fn stts_stats(stbl: &[u8], timescale: u32) -> io::Result<(f64, f64, f64)> {
    let Some(stts) = find(stbl, *b"stts")? else {
        return Ok((0.0, 0.0, 0.0));
    };
    let mut cursor = Cursor::new(stts);
    cursor.full_header()?;
    let entries = cursor.u32()?;
    let mut total_samples = 0u64;
    let mut total_ticks = 0u64;
    let mut counts: HashMap<u32, u64> = HashMap::new();
    for _ in 0..entries {
        if cursor.remaining().len() < 8 {
            break;
        }
        let count = u64::from(cursor.u32()?);
        let delta = cursor.u32()?;
        total_samples = total_samples.saturating_add(count);
        total_ticks = total_ticks.saturating_add(count.saturating_mul(u64::from(delta)));
        if delta > 0 && count > 0 {
            *counts.entry(delta).or_default() += count;
        }
    }
    let ts = f64::from(timescale);
    let duration = if total_ticks > 0 {
        int_to_f64(total_ticks) / ts
    } else {
        0.0
    };
    let avg_fps = if total_ticks > 0 && total_samples > 0 {
        int_to_f64(total_samples) * ts / int_to_f64(total_ticks)
    } else {
        0.0
    };
    let declared_fps = counts
        .into_iter()
        .max_by_key(|&(delta, count)| (count, delta))
        .map_or(0.0, |(delta, _)| ts / f64::from(delta));
    Ok((avg_fps, declared_fps, duration))
}

fn parse_video_track(
    trak: &[u8],
    stbl: &[u8],
    format: FourCc,
    entry: &[u8],
    timescale: u32,
    media_duration: f64,
) -> io::Result<Option<VideoSummary>> {
    let mut cursor = Cursor::new(entry);
    if entry.len() < 28 {
        return Ok(None);
    }
    cursor.skip(24)?;
    let width = u32::from(cursor.u16()?);
    let height = u32::from(cursor.u16()?);
    if width == 0 || height == 0 {
        return Ok(None);
    }
    let boxes = entry.get(78..).unwrap_or_default();
    let Some((codec, pixel_format)) = video_codec_and_pix_fmt(format, boxes)? else {
        return Ok(None);
    };
    let rotation = tkhd_rotation(trak)?;
    let (avg_fps, declared_fps, stts_dur) = stts_stats(stbl, timescale)?;
    Ok(Some(VideoSummary {
        width,
        height,
        rotation,
        avg_fps,
        declared_fps,
        codec: codec.to_string(),
        pixel_format: pixel_format.to_string(),
        duration: if media_duration > 0.0 {
            media_duration
        } else {
            stts_dur
        },
    }))
}

fn video_codec_and_pix_fmt(
    format: FourCc,
    boxes: &[u8],
) -> io::Result<Option<(&'static str, &'static str)>> {
    match &format {
        b"avc1" | b"avc3" => {
            let Some(avcc) = find(boxes, *b"avcC")? else {
                return Ok(None);
            };
            let Some(&profile_idc) = avcc.get(1) else {
                return Ok(None);
            };
            let pix_fmt = match profile_idc {
                66 | 77 | 88 | 100 => "yuv420p",
                _ => return Ok(None),
            };
            Ok(Some(("h264", pix_fmt)))
        }
        b"hvc1" | b"hev1" => {
            let Some(hvcc) = find(boxes, *b"hvcC")? else {
                return Ok(None);
            };
            if hvcc.len() < 19 {
                return Ok(None);
            }
            let chroma = hvcc[16] & 0x03;
            let luma_depth = (hvcc[17] & 0x07) + 8;
            let chroma_depth = (hvcc[18] & 0x07) + 8;
            let pix_fmt = match (chroma, luma_depth, chroma_depth) {
                (1, 8, 8) => "yuv420p",
                (1, 10, 10) => "yuv420p10le",
                _ => return Ok(None),
            };
            Ok(Some(("hevc", pix_fmt)))
        }
        b"av01" => {
            let Some(av1c) = find(boxes, *b"av1C")? else {
                return Ok(None);
            };
            let Some(&flags) = av1c.get(2) else {
                return Ok(None);
            };
            let high_bitdepth = (flags >> 6) & 1;
            let twelve_bit = (flags >> 5) & 1;
            let monochrome = (flags >> 4) & 1;
            let sub_x = (flags >> 3) & 1;
            let sub_y = (flags >> 2) & 1;
            let pix_fmt = match (high_bitdepth, twelve_bit, monochrome, sub_x, sub_y) {
                (0, 0, 0, 1, 1) => "yuv420p",
                (1, 0, 0, 1, 1) => "yuv420p10le",
                _ => return Ok(None),
            };
            Ok(Some(("av1", pix_fmt)))
        }
        b"vp09" => {
            let Some(vpcc) = find(boxes, *b"vpcC")? else {
                return Ok(None);
            };
            let Some(&bits_byte) = vpcc.get(6) else {
                return Ok(None);
            };
            let bit_depth = bits_byte >> 4;
            let chroma_sub = (bits_byte >> 1) & 0x07;
            let pix_fmt = match (bit_depth, chroma_sub) {
                (8, 0 | 1) => "yuv420p",
                (10, 0 | 1) => "yuv420p10le",
                _ => return Ok(None),
            };
            Ok(Some(("vp9", pix_fmt)))
        }
        _ => Ok(None),
    }
}

fn parse_audio_track(
    format: FourCc,
    entry: &[u8],
    udta: &str,
    hdlr: &str,
) -> io::Result<Option<AudioProbe>> {
    if entry.len() < 28 {
        return Ok(None);
    }
    let mut cursor = Cursor::new(entry);
    cursor.skip(8)?;
    let version = cursor.u16()?;
    cursor.skip(6)?;
    let mut channels = u32::from(cursor.u16()?);
    cursor.skip(6)?;
    let mut sample_rate = cursor.u32()? >> 16;
    let boxes_at = match version {
        1 => 44,
        2 => {
            let mut v2 = Cursor::new(entry.get(32..).unwrap_or_default());
            sample_rate = float_to_int::<u32, _>(f64::from_bits(v2.u64()?));
            channels = v2.u32()?;
            64
        }
        _ => 28,
    };
    let boxes = entry.get(boxes_at..).unwrap_or_default();

    let codec = match &format {
        b"mp4a" => {
            let esds = match find(boxes, *b"esds")? {
                Some(box_bytes) => Some(box_bytes),
                None => find_path(boxes, &[b"wave", b"esds"])?,
            };
            let Some(esds) = esds else {
                return Ok(None);
            };
            let Some(esds) = parse_esds(esds)? else {
                return Ok(None);
            };
            match esds.object_type {
                0x40 | 0x66 | 0x67 | 0x68 => {
                    if let Some((asc_sr, asc_ch)) = asc_rate(&esds.config) {
                        sample_rate = asc_sr;
                        if asc_ch > 0 {
                            channels = u32::from(asc_ch);
                        }
                    }
                    "aac"
                }
                0x69 | 0x6b => "mp3",
                _ => return Ok(None),
            }
        }
        b"Opus" => {
            if let Some(dops) = find(boxes, *b"dOps")?
                && let Some(&ch) = dops.get(1)
                && ch > 0
            {
                channels = u32::from(ch);
            }
            sample_rate = 48_000;
            "opus"
        }
        _ => return Ok(None),
    };

    let title = if !udta.is_empty() {
        udta.to_string()
    } else if !is_generic_handler(hdlr) {
        hdlr.to_string()
    } else {
        String::new()
    };

    Ok(Some(AudioProbe {
        codec: codec.to_string(),
        channels,
        sample_rate,
        title,
    }))
}

fn is_generic_handler(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.is_empty()
        || lower.contains("handler")
        || lower.contains("media")
        || lower.contains("produced by")
}
