use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use bt_editor::whisper::{Gpu, Hardware, Line, Model, Pick, build_for};
use bt_editor::{AudioRange, Span};
use serde::Deserialize;
use serde_json::{Value, json};

use super::editor::{check_video, media_info};
use super::{ApiError, Reply, Shared, blocking, empty};
use crate::backend::Speech;
use crate::state::{AppState, JobKind, Throttle};

const NVIDIA: u32 = 0x10DE;
const MAX_TRACKS: usize = 16;
const MAX_LINES: usize = 5000;
const MAX_LINE_CHARS: usize = 500;

struct Machine {
    hardware: Hardware,
    summary: Value,
}

async fn machine(state: &Arc<AppState>) -> Result<Machine, ApiError> {
    let system = Arc::clone(&state.backends.system);
    let (adapters, ram) = blocking(move || Ok((system.adapters(), system.memory()))).await?;
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let hardware = Hardware {
        gpus: adapters
            .iter()
            .map(|adapter| Gpu {
                is_nvidia: adapter.vendor_id == NVIDIA,
                vram: adapter.dedicated_vram,
            })
            .collect(),
        ram,
        cores,
    };
    let gpu = adapters
        .iter()
        .filter(|adapter| adapter.vendor_id == NVIDIA)
        .max_by_key(|adapter| adapter.dedicated_vram)
        .or_else(|| adapters.iter().max_by_key(|adapter| adapter.dedicated_vram));
    let summary = json!({
        "gpu": gpu.map(|adapter| adapter.name.clone()),
        "vram": gpu.map_or(0, |adapter| adapter.dedicated_vram),
        "ram": ram,
        "cores": cores,
    });
    Ok(Machine { hardware, summary })
}

pub(super) async fn status(state: Shared) -> Reply {
    let machine = machine(&state.0).await?;
    let editor = Arc::clone(&state.backends.editor);
    let hardware = machine.hardware.clone();
    let status = blocking(move || Ok(editor.whisper(&hardware))).await?;
    Ok(Json(json!({
        "status": status,
        "hardware": machine.summary,
        "download": state.running_job(JobKind::Whisper),
        "making": state
            .running_source(JobKind::Subtitles)
            .map(|(job, path)| json!({ "job": job, "path": path })),
        "made": state
            .unclaimed(JobKind::Subtitles)
            .into_iter()
            .map(|(job, path)| json!({ "job": job, "path": path }))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub(super) struct ClaimBody {
    job: u64,
}

pub(super) async fn claim(state: Shared, Json(body): Json<ClaimBody>) -> Reply {
    let lines = state
        .claim(body.job, JobKind::Subtitles)
        .ok_or_else(|| ApiError::gone("Those subtitles were already used."))?;
    Ok(Json(json!({ "lines": lines })))
}

#[derive(Deserialize)]
pub(super) struct DownloadBody {
    model: Model,
}

pub(super) async fn download(state: Shared, Json(body): Json<DownloadBody>) -> Reply {
    let machine = machine(&state.0).await?;
    let pick = Pick {
        build: build_for(&machine.hardware),
        model: body.model,
    };
    let (id, cancel) = match state.exclusive_job(JobKind::Whisper) {
        Ok(job) => job,
        Err(running) => return Ok(Json(json!({ "job": running }))),
    };
    let shared = Arc::clone(&state.0);
    let guard = state.guard_job(id);
    tokio::task::spawn_blocking(move || {
        let throttle = Throttle::new();
        let progress = |frac: f64| {
            if throttle.ready(frac) {
                shared.job_progress(id, frac);
            }
        };
        let outcome = shared
            .backends
            .editor
            .download_whisper(pick, &progress, &cancel)
            .map(|()| "ready".to_string());
        guard.finish(outcome);
    });
    Ok(Json(json!({ "job": id })))
}

#[derive(Deserialize)]
pub(super) struct MakeBody {
    path: PathBuf,
    model: Model,
    tracks: Vec<u32>,
    #[serde(default)]
    audio_ranges: Vec<AudioRange>,
    start: f64,
    end: f64,
}

pub(super) async fn make(state: Shared, Json(body): Json<MakeBody>) -> Reply {
    if body.tracks.is_empty() {
        return Err(ApiError::bad(
            "Turn on a sound track to make subtitles from it.",
        ));
    }
    if body.tracks.len() > MAX_TRACKS {
        return Err(ApiError::bad(
            "That's more sound tracks than a clip can have.",
        ));
    }
    let span = Span {
        start: body.start.max(0.0),
        end: body.end,
    };
    if !span.start.is_finite() || !span.end.is_finite() || span.end <= span.start {
        return Err(ApiError::bad(
            "The clip is empty. Move the end marker after the start.",
        ));
    }
    if !super::ffmpeg_status(&state.0).await?.found {
        return Err(ApiError::bad(
            "ffmpeg isn't set up yet. Get it in Settings, under Editor.",
        ));
    }
    check_video(&body.path).await?;
    let info = media_info(&state.0, &body.path).await?;
    AudioRange::validate_all(&body.audio_ranges, &info).map_err(ApiError::bad)?;
    let machine = machine(&state.0).await?;
    let speech = Speech {
        pick: Pick {
            build: build_for(&machine.hardware),
            model: body.model,
        },
        tracks: body.tracks,
        audio_ranges: body.audio_ranges,
        span,
    };
    let (id, cancel) = state
        .exclusive_job_for(JobKind::Subtitles, body.path.clone())
        .map_err(|_running| {
            ApiError::bad("Subtitles are already being made. Wait for that to finish first.")
        })?;
    let shared = Arc::clone(&state.0);
    let guard = state.guard_job(id);
    tokio::task::spawn_blocking(move || {
        let throttle = Throttle::new();
        let progress = |frac: f64| {
            if throttle.ready(frac) {
                shared.job_progress(id, frac);
            }
        };
        let outcome = shared
            .backends
            .editor
            .transcribe(&info, &speech, &progress, &cancel)
            .and_then(|lines| {
                serde_json::to_string(&lines)
                    .map_err(|err| format!("Couldn't pass the subtitles back: {err}"))
            });
        guard.finish(outcome);
    });
    Ok(Json(json!({ "job": id })))
}

#[derive(Deserialize)]
pub(super) struct SaveBody {
    path: PathBuf,
    lines: Vec<Line>,
}

pub(super) async fn save(Json(body): Json<SaveBody>) -> Reply {
    let is_srt = body
        .path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("srt"));
    if !body.path.is_absolute() || !is_srt {
        return Err(ApiError::bad("Pick a .srt file to save the subtitles to."));
    }
    if body.lines.len() > MAX_LINES
        || body
            .lines
            .iter()
            .any(|line| line.text.chars().count() > MAX_LINE_CHARS)
    {
        return Err(ApiError::bad("Those subtitles are too long to save."));
    }
    let text = bt_editor::whisper::to_srt(&body.lines);
    let path = body.path;
    blocking(move || {
        std::fs::write(&path, text).map_err(|err| format!("Couldn't save the subtitles: {err}"))
    })
    .await?;
    Ok(empty())
}
