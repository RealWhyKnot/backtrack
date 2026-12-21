mod atoms;

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use bt_core::media::{PacketSource, StreamKind, Track};
use bt_num::{int_to_f64, saturate};

use crate::boxes::{Out, gcd, rescale};
use crate::plan::{self, Plan, TrackPlan};
use crate::{MuxOptions, MuxReport};

use atoms::{ftyp, moov};

const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

#[derive(Default)]
pub(crate) struct Tuning {
    pub(crate) force_co64: bool,
}

type CompositionRuns = Option<(u8, Vec<(u32, i32)>)>;

struct Built {
    id: u32,
    stts: Vec<(u32, u32)>,
    ctts: CompositionRuns,
    stss: Option<Vec<u32>>,
    sizes: Vec<u32>,
    chunks: Vec<(u64, u32)>,
    media_duration: u64,
    edits: Vec<(u64, i64)>,
    movie_duration: u64,
    max_size: u32,
    total_bytes: u64,
    enabled: bool,
    alternate_group: i16,
}

fn bad(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn movie_timescale(tracks: &[TrackPlan]) -> u32 {
    let mut lcm: u64 = 1;
    for track_plan in tracks {
        let ts = u64::from(track_plan.track.timescale());
        lcm = lcm / gcd(lcm, ts) * ts;
        if lcm > 10_000_000 {
            return tracks
                .iter()
                .map(|track_plan| track_plan.track.timescale())
                .max()
                .unwrap_or(1000);
        }
    }
    saturate::<u32, _>(lcm)
}

fn default_duration(track: &Track) -> u32 {
    match &track.kind {
        StreamKind::Video(video) if video.fps_num > 0 => saturate::<u32, _>(
            (u64::from(video.timescale) * u64::from(video.fps_den.max(1))
                / u64::from(video.fps_num))
            .max(1),
        ),
        StreamKind::Audio(audio) if audio.sample_rate > 0 => saturate::<u32, _>(
            (1024u64 * u64::from(audio.timescale) / u64::from(audio.sample_rate)).max(1),
        ),
        _ => 1,
    }
}

fn time_to_sample(plan: &TrackPlan) -> io::Result<(Vec<(u32, u32)>, u64)> {
    let samples = &plan.samples;
    let mut stts: Vec<(u32, u32)> = Vec::new();
    let mut media_duration: u64 = 0;
    for (idx, sample) in samples.iter().enumerate() {
        let delta = match samples.get(idx + 1) {
            Some(next) => next.dts - sample.dts,
            None if sample.duration > 0 => i64::from(sample.duration),
            None => match stts.last() {
                Some(&(_, prev_delta)) if prev_delta > 0 => i64::from(prev_delta),
                _ => i64::from(default_duration(&plan.track)),
            },
        };
        let delta = u32::try_from(delta).map_err(|error| {
            tracing::debug!("track {} packet gap {delta}: {error}", plan.track.id);
            bad(format!(
                "Track {} has a gap between packets that is too long to save.",
                plan.track.id
            ))
        })?;
        media_duration += u64::from(delta);
        match stts.last_mut() {
            Some((count, prev_delta)) if *prev_delta == delta => *count += 1,
            _ => stts.push((1, delta)),
        }
    }
    Ok((stts, media_duration))
}

fn lead(plan: &TrackPlan) -> i64 {
    (plan.samples[0].dts - plan::min_pts(&plan.samples)).max(0)
}

fn composition_offsets(plan: &TrackPlan, lead: i64) -> io::Result<CompositionRuns> {
    let offsets: Vec<i64> = plan
        .samples
        .iter()
        .map(|sample| sample.pts - sample.dts + lead)
        .collect();
    if offsets.iter().all(|&offset| offset == 0) {
        return Ok(None);
    }
    let version = u8::from(offsets.iter().any(|&offset| offset < 0));
    let mut runs: Vec<(u32, i32)> = Vec::new();
    for &offset in &offsets {
        let offset = i32::try_from(offset).map_err(|error| {
            tracing::debug!(
                "track {} composition offset {offset}: {error}",
                plan.track.id
            );
            bad(format!(
                "Track {} has timestamps that can't be stored in an MP4.",
                plan.track.id
            ))
        })?;
        match runs.last_mut() {
            Some((count, prev_offset)) if *prev_offset == offset => *count += 1,
            _ => runs.push((1, offset)),
        }
    }
    Ok(Some((version, runs)))
}

fn sync_samples(plan: &TrackPlan) -> Option<Vec<u32>> {
    let samples = &plan.samples;
    if samples.iter().all(|sample| sample.keyframe) {
        return None;
    }
    Some(
        samples
            .iter()
            .enumerate()
            .filter(|(_, sample)| sample.keyframe)
            .map(|(idx, _)| saturate::<u32, _>(idx) + 1)
            .collect(),
    )
}

fn edit_list(
    plan: &TrackPlan,
    zero: (i64, u32),
    movie_ts: u32,
    media_duration: u64,
    lead: i64,
) -> Vec<(u64, i64)> {
    let samples = &plan.samples;
    let ts = plan.track.timescale();
    let dts0 = samples[0].dts;
    let first_pts = plan::min_pts(samples);
    let zero_here = rescale(i128::from(zero.0), zero.1, ts);
    let mut media_time = i128::from(first_pts - dts0 + lead);
    let mut edits = Vec::new();
    let empty = rescale(i128::from(first_pts), ts, movie_ts)
        - rescale(i128::from(zero.0), zero.1, movie_ts);
    if empty > 0 {
        edits.push((empty.cast_unsigned(), -1));
    } else if first_pts < zero_here {
        media_time += i128::from(zero_here - first_pts);
    }
    let media_time = saturate::<i64, _>(media_time.min(i128::from(media_duration)));
    let shown = media_duration.cast_signed() - media_time;
    edits.push((
        (rescale(i128::from(shown), ts, movie_ts).max(0)).cast_unsigned(),
        media_time,
    ));
    edits
}

fn build_track(plan: &TrackPlan, id: u32, zero: (i64, u32), movie_ts: u32) -> io::Result<Built> {
    let samples = &plan.samples;
    let (stts, media_duration) = time_to_sample(plan)?;
    let lead = lead(plan);
    let ctts = composition_offsets(plan, lead)?;
    let sync_table = sync_samples(plan);
    let edits = edit_list(plan, zero, movie_ts, media_duration, lead);
    let movie_duration = edits.iter().map(|edit| edit.0).sum();

    Ok(Built {
        id,
        stts,
        ctts,
        stss: sync_table,
        sizes: samples.iter().map(|sample| sample.size).collect(),
        chunks: Vec::new(),
        media_duration,
        edits,
        movie_duration,
        max_size: samples.iter().map(|sample| sample.size).max().unwrap_or(0),
        total_bytes: samples.iter().map(|sample| u64::from(sample.size)).sum(),
        enabled: true,
        alternate_group: 0,
    })
}

fn track_ids(plan: &Plan) -> Vec<u32> {
    let ids: Vec<u32> = plan
        .tracks
        .iter()
        .map(|track_plan| track_plan.track.id)
        .collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() == ids.len() && !ids.contains(&0) {
        ids
    } else {
        (1..=saturate::<u32, _>(ids.len())).collect()
    }
}

fn part_path(out: &Path) -> io::Result<PathBuf> {
    if out.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The clip needs a file name.",
        ));
    }
    Ok(bt_core::temp::part_path(out))
}

pub(crate) fn write(
    source: &mut dyn PacketSource,
    out: &Path,
    options: &MuxOptions,
    tuning: &Tuning,
) -> io::Result<MuxReport> {
    let plan = plan::build(source.tracks(), source.packets(), options)?;
    let movie_ts = movie_timescale(&plan.tracks);
    let ids = track_ids(&plan);
    let mut built = Vec::with_capacity(plan.tracks.len());
    let mut first_audio = true;
    for (track_plan, &id) in plan.tracks.iter().zip(&ids) {
        let mut entry = build_track(track_plan, id, plan.zero, movie_ts)?;
        if !track_plan.track.is_video() {
            entry.alternate_group = 1;
            entry.enabled = first_audio;
            first_audio = false;
        }
        built.push(entry);
    }
    let mut rel: u64 = 0;
    let mut previous: Option<usize> = None;
    for (track_idx, sample) in plan.order() {
        let entry = &mut built[track_idx];
        if previous == Some(track_idx) {
            if let Some(last) = entry.chunks.last_mut() {
                last.1 += 1;
            }
        } else {
            entry.chunks.push((rel, 1));
        }
        previous = Some(track_idx);
        rel += u64::from(sample.size);
    }
    let payload = rel;

    let mut head = Out::default();
    ftyp(&mut head, &plan);
    let title = options.title.as_deref();
    let mut co64 = tuning.force_co64;
    let (moov_bytes, mdat_header) = loop {
        let probe = saturate::<u64, _>(moov(&plan, &built, 0, co64, movie_ts, title).len());
        let large = payload + 8 > u64::from(u32::MAX);
        let header = if large { 16 } else { 8 };
        let base = saturate::<u64, _>(head.buf.len()) + probe + header;
        if !co64 && base + payload > u64::from(u32::MAX) {
            co64 = true;
            continue;
        }
        break (moov(&plan, &built, base, co64, movie_ts, title), header);
    };
    head.bytes(&moov_bytes);
    drop(moov_bytes);
    let duration = int_to_f64(
        built
            .iter()
            .map(|entry| entry.movie_duration)
            .max()
            .unwrap_or(0),
    ) / f64::from(movie_ts);
    drop(built);
    if mdat_header == 16 {
        head.u32(1);
        head.bytes(b"mdat");
        head.u64(payload + 16);
    } else {
        head.u32(saturate::<u32, _>(payload + 8));
        head.bytes(b"mdat");
    }

    let part = part_path(out)?;
    let result = stream(source, &plan, &head.buf, payload, &part);
    match result {
        Ok(bytes) => {
            if let Err(error) = std::fs::rename(&part, out) {
                let _ = std::fs::remove_file(&part);
                return Err(error);
            }
            let video_frames = plan
                .tracks
                .iter()
                .find(|track_plan| track_plan.track.is_video())
                .map_or(0, |track_plan| saturate::<u64, _>(track_plan.samples.len()));
            Ok(MuxReport {
                bytes,
                duration,
                video_frames,
            })
        }
        Err(error) => {
            let _ = std::fs::remove_file(&part);
            Err(error)
        }
    }
}

#[cfg(windows)]
fn lower_io_priority(file: &File) -> windows::core::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_IO_PRIORITY_HINT_INFO, FileIoPriorityHintInfo, IoPriorityHintLow,
        SetFileInformationByHandle,
    };
    #[repr(C, align(8))]
    struct Aligned(FILE_IO_PRIORITY_HINT_INFO);
    let info = Aligned(FILE_IO_PRIORITY_HINT_INFO {
        PriorityHint: IoPriorityHintLow,
    });
    // SAFETY: `file` is open, and `info` is an aligned FILE_IO_PRIORITY_HINT_INFO of the size passed.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileIoPriorityHintInfo,
            std::ptr::from_ref(&info).cast(),
            saturate::<u32, _>(std::mem::size_of::<FILE_IO_PRIORITY_HINT_INFO>()),
        )
    }
}

#[cfg(not(windows))]
fn lower_io_priority(_file: &File) -> io::Result<()> {
    Ok(())
}

fn stream(
    source: &mut dyn PacketSource,
    plan: &Plan,
    head: &[u8],
    payload: u64,
    part: &Path,
) -> io::Result<u64> {
    let file = File::create(part)?;
    let _ = lower_io_priority(&file);
    file.set_len(saturate::<u64, _>(head.len()) + payload)?;
    let mut writer = BufWriter::with_capacity(1 << 20, file);
    writer.write_all(head)?;
    let mut data = Vec::new();
    for (_, sample) in plan.order() {
        source.read(saturate::<usize, _>(sample.packet), &mut data)?;
        if data.len() != saturate::<usize, _>(sample.size) {
            return Err(bad(format!(
                "Packet {} came back as {} bytes instead of {}.",
                sample.packet,
                data.len(),
                sample.size
            )));
        }
        writer.write_all(&data)?;
    }
    let file = writer
        .into_inner()
        .map_err(std::io::IntoInnerError::into_error)?;
    let written = file.metadata()?.len();
    file.sync_all()?;
    drop(file);
    Ok(written)
}
