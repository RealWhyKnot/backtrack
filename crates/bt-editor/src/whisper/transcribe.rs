use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use bt_num::{int_to_f64, saturate};
use serde::{Deserialize, Serialize};

use super::pack::Whisper;
use super::pick::Build;
use crate::plan::gain::{SAMPLE_RATE, range_filter};
use crate::plan::{MAX_INLINE_GRAPH, num};
use crate::proc::{QUIET, command, run};
use crate::{AudioRange, Ffmpeg, MediaInfo, Span};

const LINE_CHARS: &str = "42";
const AUDIO_SHARE: f64 = 0.1;
const NO_TRACKS: &str = "Turn on a sound track to make subtitles from it.";
static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

pub struct Request<'ctx> {
    pub info: &'ctx MediaInfo,
    pub tracks: &'ctx [u32],
    pub audio_ranges: &'ctx [AudioRange],
    pub span: Span,
}

fn speech_graph(req: &Request<'_>) -> String {
    let mut graph = String::new();
    let mut inputs = String::new();
    for (index, track) in req.tracks.iter().enumerate() {
        if let Some(filter) = range_filter(req.audio_ranges, *track, &[req.span]) {
            let _ = write!(
                graph,
                "[0:a:{track}]aresample={SAMPLE_RATE}:async=1:first_pts=0{filter}[voice{index}];"
            );
            let _ = write!(inputs, "[voice{index}]");
        } else {
            let _ = write!(inputs, "[0:a:{track}]");
        }
    }
    let _ = write!(
        graph,
        "{inputs}amix=inputs={}:normalize=0[speech]",
        req.tracks.len()
    );
    graph
}

pub(crate) fn audio_args(req: &Request<'_>, wav: &Path) -> Result<Vec<String>, String> {
    if req.tracks.is_empty() {
        return Err(NO_TRACKS.into());
    }
    if let Some(missing) = req
        .tracks
        .iter()
        .find(|&&track| req.info.audio.get(saturate::<usize, _>(track)).is_none())
    {
        return Err(format!("Sound track {missing} isn't in the file."));
    }
    let mut args: Vec<String> = QUIET.iter().map(|flag| (*flag).to_string()).collect();
    args.push("-y".into());
    args.extend([
        "-ss".into(),
        num(req.span.start),
        "-to".into(),
        num(req.span.end),
        "-i".into(),
        req.info.path.to_string_lossy().into_owned(),
    ]);
    AudioRange::validate_all(req.audio_ranges, req.info)?;
    if let [only] = req.tracks
        && req.audio_ranges.is_empty()
    {
        args.extend(["-map".into(), format!("0:a:{only}")]);
    } else {
        let graph = speech_graph(req);
        if graph.len() > MAX_INLINE_GRAPH {
            let path = wav.with_extension("graph");
            let tmp = wav.with_extension("graph.tmp");
            std::fs::write(&tmp, graph)
                .and_then(|()| std::fs::rename(&tmp, &path))
                .map_err(|err| format!("Couldn't prepare the subtitle audio mix: {err}"))?;
            args.extend([
                "-/filter_complex".into(),
                path.to_string_lossy().into_owned(),
            ]);
        } else {
            args.extend(["-filter_complex".into(), graph]);
        }
        args.extend(["-map".into(), "[speech]".into()]);
    }
    args.extend(
        [
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
        ]
        .map(String::from),
    );
    args.push(wav.to_string_lossy().into_owned());
    Ok(args)
}

pub(crate) fn whisper_args(whisper: &Whisper, wav: &Path, out: &Path, cores: usize) -> Vec<String> {
    let threads = match whisper.build {
        Build::Cpu => cores.clamp(1, 16),
        Build::Cuda => cores.clamp(1, 4),
    };
    let mut args = vec![
        "-m".to_string(),
        whisper.model.to_string_lossy().into_owned(),
        "-f".into(),
        wav.to_string_lossy().into_owned(),
        "-l".into(),
        "auto".into(),
        "-oj".into(),
        "-of".into(),
        out.to_string_lossy().into_owned(),
        "-ml".into(),
        LINE_CHARS.into(),
        "-sow".into(),
        "-np".into(),
        "-t".into(),
        threads.to_string(),
    ];
    if whisper.build == Build::Cpu {
        args.push("-ng".into());
    }
    args
}

pub(crate) fn heard_until(text: &str) -> Option<f64> {
    let (_, rest) = text.rsplit_once("--> ")?;
    let stamp = rest.get(..12)?;
    let mut parts = stamp.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let mins: f64 = parts.next()?.parse().ok()?;
    let secs: f64 = parts.next()?.parse().ok()?;
    Some(hours * 3600.0 + mins * 60.0 + secs)
}

#[derive(Deserialize)]
struct Output {
    transcription: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    offsets: Offsets,
    text: String,
}

#[derive(Deserialize)]
struct Offsets {
    from: i64,
    to: i64,
}

fn is_sound_tag(text: &str) -> bool {
    let wrapped = |open: char, close: char| text.starts_with(open) && text.ends_with(close);
    wrapped('[', ']')
        || wrapped('(', ')')
        || wrapped('*', '*')
        || text.chars().all(|ch| !ch.is_alphanumeric())
}

pub(crate) fn parse(json: &[u8], offset: f64) -> Result<Vec<Line>, String> {
    let text = String::from_utf8_lossy(json);
    let out: Output = serde_json::from_str(&text)
        .map_err(|err| format!("Couldn't read what the speech recognizer heard: {err}"))?;
    let ms = |millis: i64| offset + int_to_f64(millis.max(0)) / 1000.0;
    Ok(out
        .transcription
        .into_iter()
        .filter_map(|seg| {
            let text = seg.text.trim().to_string();
            (!text.is_empty() && !is_sound_tag(&text) && seg.offsets.to > seg.offsets.from).then(
                || Line {
                    start: ms(seg.offsets.from),
                    end: ms(seg.offsets.to),
                    text,
                },
            )
        })
        .collect())
}

struct WorkDir(PathBuf);

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn transcribe(
    ff: &Ffmpeg,
    whisper: &Whisper,
    req: &Request<'_>,
    work_dir: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Vec<Line>, String> {
    progress(0.0);
    let length = (req.span.end - req.span.start).max(0.001);
    let work = WorkDir(work_dir.join(format!(
        "whisper-{}-{}",
        std::process::id(),
        RUN_SEQ.fetch_add(1, Ordering::Relaxed)
    )));
    std::fs::create_dir_all(&work.0)
        .map_err(|err| format!("Couldn't make a folder for subtitles: {err}"))?;
    let wav = work.0.join("speech.wav");
    run(
        command(&ff.exe).args(audio_args(req, &wav)?),
        Some(cancel),
        None,
        |_| {},
    )
    .map_err(String::from)?;
    progress(AUDIO_SHARE);
    let out = work.0.join("speech");
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let mut heard = String::new();
    run(
        command(&whisper.exe)
            .current_dir(&work.0)
            .args(whisper_args(whisper, &wav, &out, cores)),
        Some(cancel),
        None,
        |chunk| {
            heard.push_str(&String::from_utf8_lossy(chunk));
            if let Some(until) = heard.lines().last().and_then(heard_until) {
                progress(AUDIO_SHARE + (1.0 - AUDIO_SHARE) * (until / length).min(0.99));
            }
            if let Some(cut) = heard.rfind('\n') {
                heard.drain(..cut);
            }
        },
    )
    .map_err(String::from)?;
    let json = std::fs::read(out.with_extension("json"))
        .map_err(|err| format!("The speech recognizer didn't save what it heard: {err}"))?;
    let lines = parse(&json, req.span.start)?;
    progress(1.0);
    Ok(lines)
}
