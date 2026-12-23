mod source;
mod tables;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use bt_core::media::{
    AudioCodec, AudioConfig, StreamKind, Track, TrackRole, VideoCodec, VideoConfig,
};
use bt_num::{float_to_int, int_to_f64, saturate};

use crate::boxes::{Cursor, FourCc, children, find, find_path, gcd, invalid, rescale};

pub(crate) use source::range;
use tables::sample_table;

#[derive(Clone, Copy, Debug)]
pub(crate) struct SampleRef {
    pub(crate) offset: u64,
    pub(crate) size: u32,
    pub(crate) dts: i64,
    pub(crate) pts: i64,
    pub(crate) duration: u32,
    pub(crate) keyframe: bool,
}

pub(crate) struct Reader {
    pub(crate) file: File,
    pub(crate) tracks: Vec<Track>,
    pub(crate) samples: Vec<Vec<SampleRef>>,
    pub(crate) duration: f64,
}

fn fragmented() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "Fragmented MP4 files can't be read here.",
    )
}

pub(crate) fn read_moov(file: &mut File) -> io::Result<Vec<u8>> {
    let len = file.metadata()?.len();
    let mut pos = 0u64;
    let mut moov = None;
    while pos + 8 <= len {
        file.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8])?;
        let mut size = u64::from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]));
        let kind: FourCc = [header[4], header[5], header[6], header[7]];
        let mut header_len = 8;
        if size == 1 {
            file.read_exact(&mut header[8..])?;
            size = u64::from_be_bytes(header[8..16].try_into().unwrap_or_default());
            header_len = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < header_len || pos + size > len {
            if moov.is_some() {
                break;
            }
            return Err(invalid("The file is damaged or not an MP4."));
        }
        match &kind {
            b"moov" => {
                let body_len = usize::try_from(size - header_len).map_err(|error| {
                    tracing::debug!("moov body of {} bytes: {error}", size - header_len);
                    invalid("The movie header is too big.")
                })?;
                let mut body = vec![0u8; body_len];
                file.read_exact(&mut body)?;
                moov = Some(body);
            }
            b"moof" => return Err(fragmented()),
            _ => {}
        }
        pos += size;
    }
    moov.ok_or_else(|| invalid("The file has no movie header."))
}

pub(crate) fn open(path: &Path) -> io::Result<Reader> {
    let mut file = File::open(path)?;
    let moov = read_moov(&mut file)?;
    if find(&moov, *b"mvex")?.is_some() {
        return Err(fragmented());
    }
    let mvhd = find(&moov, *b"mvhd")?.ok_or_else(|| invalid("The file has no movie header."))?;
    let mut cursor = Cursor::new(mvhd);
    let (version, _) = cursor.full_header()?;
    let (movie_ts, movie_duration) = if version == 1 {
        cursor.skip(16)?;
        (cursor.u32()?, cursor.u64()?)
    } else {
        cursor.skip(8)?;
        (cursor.u32()?, u64::from(cursor.u32()?))
    };
    let movie_ts = movie_ts.max(1);
    let mut tracks = Vec::new();
    let mut samples = Vec::new();
    for child in children(&moov) {
        let (kind, body) = child?;
        if &kind != b"trak" {
            continue;
        }
        let audio_before = tracks
            .iter()
            .filter(|track: &&Track| !track.is_video())
            .count();
        if let Some((track, list)) = parse_trak(body, movie_ts, audio_before)? {
            tracks.push(track);
            samples.push(list);
        }
    }
    if tracks.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "The file has no H.264, HEVC, AV1 or AAC tracks.",
        ));
    }
    let mut duration = int_to_f64(movie_duration) / f64::from(movie_ts);
    if duration <= 0.0 {
        duration = tracks
            .iter()
            .zip(&samples)
            .filter_map(|(track, track_samples)| {
                track_samples.last().map(|last| {
                    int_to_f64(last.pts + i64::from(last.duration)) / f64::from(track.timescale())
                })
            })
            .fold(0.0, f64::max);
    }
    Ok(Reader {
        file,
        tracks,
        samples,
        duration,
    })
}

pub(crate) struct Names {
    pub(crate) hdlr: String,
    pub(crate) udta: String,
}

fn role_from(names: &Names) -> Option<TrackRole> {
    let text = format!("{} {}", names.hdlr, names.udta).to_lowercase();
    if text.contains("other apps") {
        Some(TrackRole::ExtraApps)
    } else if text.contains("mic") {
        Some(TrackRole::Microphone)
    } else if text.contains("game") {
        Some(TrackRole::Game)
    } else if text.contains("system") || text.contains("desktop") {
        Some(TrackRole::System)
    } else if text.contains("mix") {
        Some(TrackRole::Mix)
    } else {
        None
    }
}

fn handler_name(body: &[u8]) -> String {
    let raw = body.get(24..).unwrap_or_default();
    let raw = match raw.first() {
        Some(&len) if saturate::<usize, _>(len) == raw.len() - 1 && len > 0 => &raw[1..],
        _ => raw,
    };
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).trim().to_string()
}

fn field_after_times(body: &[u8]) -> io::Result<u32> {
    let mut cursor = Cursor::new(body);
    let (version, _) = cursor.full_header()?;
    cursor.skip(if version == 1 { 16 } else { 8 })?;
    cursor.u32()
}

pub(crate) fn track_names(trak: &[u8], hdlr: &[u8]) -> io::Result<Names> {
    let udta = find_path(trak, &[b"udta", b"name"])?
        .map(|name| {
            String::from_utf8_lossy(name)
                .trim_end_matches('\0')
                .trim()
                .to_string()
        })
        .unwrap_or_default();
    Ok(Names {
        hdlr: handler_name(hdlr),
        udta,
    })
}

fn video_config(
    format: FourCc,
    entry: &[u8],
    samples: &[SampleRef],
    ts: u32,
) -> io::Result<VideoConfig> {
    let (codec, config): (VideoCodec, &FourCc) = match &format {
        b"avc1" | b"avc3" => (VideoCodec::H264, b"avcC"),
        b"hvc1" | b"hev1" => (VideoCodec::Hevc, b"hvcC"),
        _ => (VideoCodec::Av1, b"av1C"),
    };
    let mut cursor = Cursor::new(entry);
    cursor.skip(24)?;
    let width = u32::from(cursor.u16()?);
    let height = u32::from(cursor.u16()?);
    let boxes = entry.get(78..).unwrap_or_default();
    let Some(private) = find(boxes, *config)? else {
        return Err(invalid("A video track has no codec setup box."));
    };
    let (fps_num, fps_den) = frame_rate(samples, ts);
    Ok(VideoConfig {
        codec,
        width,
        height,
        fps_num,
        fps_den,
        timescale: ts,
        codec_private: private.to_vec(),
    })
}

fn parse_trak(
    trak: &[u8],
    movie_ts: u32,
    audio_before: usize,
) -> io::Result<Option<(Track, Vec<SampleRef>)>> {
    let tkhd =
        find(trak, *b"tkhd")?.ok_or_else(|| invalid("A track in the file has no tkhd box."))?;
    let id = field_after_times(tkhd)?;

    let mdia =
        find(trak, *b"mdia")?.ok_or_else(|| invalid("A track in the file has no mdia box."))?;
    let mdhd =
        find(mdia, *b"mdhd")?.ok_or_else(|| invalid("A track in the file has no mdhd box."))?;
    let ts = field_after_times(mdhd)?;
    if ts == 0 {
        return Err(invalid("A track has no timescale."));
    }
    let hdlr = find(mdia, *b"hdlr")?.unwrap_or_default();
    let handler: FourCc = hdlr
        .get(8..12)
        .and_then(|slice| slice.try_into().ok())
        .unwrap_or_default();
    if &handler != b"vide" && &handler != b"soun" {
        return Ok(None);
    }
    let names = track_names(trak, hdlr)?;

    let stbl = find_path(mdia, &[b"minf", b"stbl"])?
        .ok_or_else(|| invalid("A track has no sample table."))?;
    let stsd =
        find(stbl, *b"stsd")?.ok_or_else(|| invalid("A track in the file has no stsd box."))?;
    let mut cursor = Cursor::new(stsd);
    cursor.full_header()?;
    cursor.u32()?;
    let Some(entry) = children(cursor.remaining()).next() else {
        return Ok(None);
    };
    let (format, entry) = entry?;

    let samples = sample_table(stbl)?;
    let shift = edit_shift(trak, movie_ts, ts)?;
    let samples: Vec<SampleRef> = samples
        .into_iter()
        .map(|sample| SampleRef {
            dts: sample.dts + shift,
            pts: sample.pts + shift,
            ..sample
        })
        .collect();

    let kind = match &format {
        b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"av01" => {
            StreamKind::Video(video_config(format, entry, &samples, ts)?)
        }
        b"mp4a" => {
            if let Some(config) = audio_entry(entry, &samples, ts)? {
                StreamKind::Audio(config)
            } else {
                tracing::info!("skipping track {id}: audio that isn't AAC");
                return Ok(None);
            }
        }
        other => {
            tracing::info!("skipping track {id}: {}", String::from_utf8_lossy(other));
            return Ok(None);
        }
    };
    let role = match &kind {
        StreamKind::Video(_) => TrackRole::Video,
        StreamKind::Audio(_) => role_from(&names).unwrap_or(if audio_before == 0 {
            TrackRole::Mix
        } else {
            TrackRole::Game
        }),
    };
    Ok(Some((Track { id, role, kind }, samples)))
}

fn frame_rate(samples: &[SampleRef], ts: u32) -> (u32, u32) {
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for sample in samples {
        if sample.duration > 0 {
            *counts.entry(sample.duration).or_default() += 1;
        }
    }
    match counts
        .into_iter()
        .max_by_key(|&(duration, count)| (count, duration))
    {
        Some((duration, _)) => {
            let divisor = saturate::<u32, _>(gcd(u64::from(ts), u64::from(duration)).max(1));
            (ts / divisor, duration / divisor)
        }
        None => (0, 1),
    }
}

fn descriptor(cursor: &mut Cursor) -> io::Result<(u8, usize)> {
    let tag = cursor.u8()?;
    let mut len = 0usize;
    for _ in 0..4 {
        let byte = cursor.u8()?;
        len = (len << 7) | saturate::<usize, _>(byte & 0x7f);
        if byte & 0x80 == 0 {
            break;
        }
    }
    Ok((tag, len))
}

pub(crate) struct Esds {
    pub(crate) object_type: u8,
    pub(crate) avg_bitrate: u32,
    pub(crate) config: Vec<u8>,
}

pub(crate) fn parse_esds(body: &[u8]) -> io::Result<Option<Esds>> {
    let mut cursor = Cursor::new(body);
    cursor.full_header()?;
    let (tag, len) = descriptor(&mut cursor)?;
    if tag != 3 {
        return Ok(None);
    }
    let mut es = Cursor::new(cursor.take(len.min(cursor.remaining().len()))?);
    es.u16()?;
    let flags = es.u8()?;
    if flags & 0x80 != 0 {
        es.skip(2)?;
    }
    if flags & 0x40 != 0 {
        let skip_len = saturate::<usize, _>(es.u8()?);
        es.skip(skip_len)?;
    }
    if flags & 0x20 != 0 {
        es.skip(2)?;
    }
    while es.remaining().len() >= 2 {
        let (tag, len) = descriptor(&mut es)?;
        let body = es.take(len.min(es.remaining().len()))?;
        if tag != 4 {
            continue;
        }
        let mut dec = Cursor::new(body);
        let object_type = dec.u8()?;
        dec.skip(4)?;
        dec.u32()?;
        let avg_bitrate = dec.u32()?;
        let mut config = Vec::new();
        while dec.remaining().len() >= 2 {
            let (tag, len) = descriptor(&mut dec)?;
            let inner = dec.take(len.min(dec.remaining().len()))?;
            if tag == 5 {
                config = inner.to_vec();
            }
        }
        return Ok(Some(Esds {
            object_type,
            avg_bitrate,
            config,
        }));
    }
    Ok(None)
}

pub(crate) fn asc_rate(config: &[u8]) -> Option<(u32, u16)> {
    const RATES: [u32; 13] = [
        96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
    ];
    let mut bits = 0u64;
    for (idx, &byte) in config.iter().take(8).enumerate() {
        bits |= u64::from(byte) << (56 - 8 * idx);
    }
    let mut at = 0;
    let mut take = |count: u32| {
        let val = (bits << at) >> (64 - count);
        at += count;
        saturate::<u32, _>(val)
    };
    if config.len() < 2 {
        return None;
    }
    if take(5) == 31 {
        take(6);
    }
    let index = take(4);
    let rate = if index == 15 {
        take(24)
    } else {
        *RATES.get(saturate::<usize, _>(index))?
    };
    let channels = saturate::<u16, _>(take(4));
    Some((rate, channels))
}

fn audio_entry(entry: &[u8], samples: &[SampleRef], ts: u32) -> io::Result<Option<AudioConfig>> {
    let mut cursor = Cursor::new(entry);
    cursor.skip(8)?;
    let version = cursor.u16()?;
    cursor.skip(6)?;
    let mut channels = cursor.u16()?;
    cursor.skip(6)?;
    let mut rate = cursor.u32()? >> 16;
    let boxes_at = match version {
        1 => 44,
        2 => {
            let mut v2 = Cursor::new(entry.get(32..).unwrap_or_default());
            rate = float_to_int::<u32, _>(f64::from_bits(v2.u64()?));
            channels = saturate::<u16, _>(v2.u32()?);
            64
        }
        _ => 28,
    };
    let boxes = entry.get(boxes_at..).unwrap_or_default();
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
    if !matches!(esds.object_type, 0x40 | 0x66 | 0x67 | 0x68) {
        return Ok(None);
    }
    if let Some((asc_rate, asc_channels)) = asc_rate(&esds.config) {
        rate = asc_rate;
        if asc_channels > 0 {
            channels = asc_channels;
        }
    }
    let bitrate = if esds.avg_bitrate > 0 {
        esds.avg_bitrate
    } else {
        let bytes: u64 = samples.iter().map(|sample| u64::from(sample.size)).sum();
        let span: i64 = samples
            .iter()
            .map(|sample| i64::from(sample.duration))
            .sum();
        if span > 0 {
            float_to_int::<u32, _>(int_to_f64(bytes) * 8.0 * f64::from(ts) / int_to_f64(span))
        } else {
            0
        }
    };
    Ok(Some(AudioConfig {
        codec: AudioCodec::Aac,
        sample_rate: rate,
        channels,
        bitrate,
        timescale: ts,
        codec_private: esds.config,
    }))
}

fn edit_shift(trak: &[u8], movie_ts: u32, ts: u32) -> io::Result<i64> {
    let Some(elst) = find_path(trak, &[b"edts", b"elst"])? else {
        return Ok(0);
    };
    let mut cursor = Cursor::new(elst);
    let (version, _) = cursor.full_header()?;
    let count = cursor.u32()?;
    let mut empty: i64 = 0;
    for _ in 0..count {
        let (duration, media_time) = if version == 1 {
            ((cursor.u64()?).cast_signed(), cursor.i64()?)
        } else {
            (i64::from(cursor.u32()?), i64::from(cursor.i32()?))
        };
        cursor.u32()?;
        if media_time == -1 {
            empty += duration;
            continue;
        }
        let empty_media = rescale(i128::from(empty), movie_ts, ts);
        return Ok(empty_media - media_time);
    }
    Ok(0)
}
