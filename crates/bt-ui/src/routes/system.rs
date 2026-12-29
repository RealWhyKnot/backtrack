use std::path::PathBuf;
use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;
use bt_core::ipc::Command;
use bt_core::settings::FPS_CHOICES;
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, Reply, Shared, blocking, empty};
use crate::backend::{PickKind, PickRequest};
use crate::state::{JobKind, Throttle};

const SAFE_FONTS: [&str; 10] = [
    "Segoe UI",
    "Arial",
    "Verdana",
    "Tahoma",
    "Trebuchet MS",
    "Georgia",
    "Times New Roman",
    "Courier New",
    "Impact",
    "Consolas",
];

fn not_running(error: &str) -> ApiError {
    tracing::debug!("send to the recorder: {error}");
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "The recorder isn't running. Start Backtrack and try again.",
    )
}

pub(super) async fn status(state: Shared) -> Reply {
    let link = Arc::clone(&state.0);
    let status = blocking(move || Ok(link.status_json())).await?;
    Ok(Json(status))
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Save {
    seconds: Option<u32>,
}

pub(super) async fn save_clip(state: Shared, Json(body): Json<Save>) -> Reply {
    state
        .link
        .send(Command::SaveClip {
            seconds: body.seconds,
        })
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

pub(super) async fn pause(state: Shared) -> Reply {
    state
        .link
        .send(Command::Pause)
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

pub(super) async fn resume(state: Shared) -> Reply {
    state
        .link
        .send(Command::Resume)
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

pub(super) async fn check_update(state: Shared) -> Reply {
    state
        .link
        .send(Command::CheckForUpdates)
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

pub(super) async fn apply_update(state: Shared) -> Reply {
    state
        .link
        .send(Command::ApplyUpdate)
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

#[derive(Deserialize)]
pub(super) struct Skip {
    version: String,
}

pub(super) async fn skip_update(state: Shared, Json(body): Json<Skip>) -> Reply {
    if body.version.trim().is_empty() {
        return Err(ApiError::bad("Say which version to skip."));
    }
    state
        .link
        .send(Command::SkipUpdate {
            version: body.version,
        })
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

pub(super) async fn info(state: Shared) -> Reply {
    let system = Arc::clone(&state.backends.system);
    let (adapters, microphones, loopback, capture, screen) = blocking(move || {
        Ok((
            system.adapters(),
            system.microphones(),
            system.process_loopback_supported(),
            system.capture_supported(),
            system.primary_screen(),
        ))
    })
    .await?;
    Ok(Json(json!({
        "adapters": adapters,
        "microphones": microphones,
        "process_loopback": loopback,
        "capture_supported": capture,
        "screen": screen.map(|(width, height)| json!({ "width": width, "height": height })),
        "default_clips_folder": bt_core::paths::default_clips_dir(),
        "fps_choices": FPS_CHOICES,
        "version": bt_core::version::VERSION,
    })))
}

pub(super) async fn fonts(state: Shared) -> Reply {
    if let Some(fonts) = state.fonts.get() {
        return Ok(Json(json!({ "fonts": fonts })));
    }
    let system = Arc::clone(&state.backends.system);
    let mut fonts = blocking(move || Ok(system.fonts())).await?;
    if fonts.is_empty() {
        fonts = SAFE_FONTS
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
    }
    let fonts = state.fonts.get_or_init(|| fonts);
    Ok(Json(json!({ "fonts": fonts })))
}

pub(super) async fn dialog(state: Shared, Json(request): Json<PickRequest>) -> Reply {
    let system = Arc::clone(&state.backends.system);
    let paths = blocking(move || {
        Ok(match request.kind {
            PickKind::Videos => system.pick_many(&request),
            _ => system.pick(&request).into_iter().collect(),
        })
    })
    .await?;
    Ok(Json(json!({ "path": paths.first(), "paths": paths })))
}

#[derive(Deserialize)]
pub(super) struct RevealBody {
    path: PathBuf,
}

pub(super) async fn reveal(state: Shared, Json(body): Json<RevealBody>) -> Reply {
    if !body.path.is_absolute() {
        return Err(ApiError::bad("That file isn't there anymore."));
    }
    let system = Arc::clone(&state.backends.system);
    blocking(move || system.reveal(&body.path)).await?;
    Ok(empty())
}

pub(super) async fn open_support(state: Shared) -> Reply {
    let system = Arc::clone(&state.backends.system);
    blocking(move || system.open_support()).await?;
    Ok(empty())
}

pub(super) async fn ffmpeg(state: Shared) -> Reply {
    let status = super::ffmpeg_status(&state.0).await?;
    let downloading = state.running_job(JobKind::Ffmpeg);
    Ok(Json(json!({ "ffmpeg": status, "job": downloading })))
}

pub(super) async fn download_ffmpeg(state: Shared) -> Reply {
    let (id, cancel) = match state.exclusive_job(JobKind::Ffmpeg) {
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
            .download_ffmpeg(&progress, &cancel)
            .map(|status| status.version);
        guard.finish(outcome);
    });
    Ok(Json(json!({ "job": id })))
}

pub(super) async fn voice(state: Shared) -> Reply {
    let status = state.backends.system.voice();
    let downloading = state.running_job(JobKind::Voice);
    Ok(Json(json!({ "voice": status, "job": downloading })))
}

pub(super) async fn download_voice(state: Shared) -> Reply {
    let (id, cancel) = match state.exclusive_job(JobKind::Voice) {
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
            .system
            .download_voice(&progress, &cancel)
            .map(|_| "ready".to_string());
        guard.finish(outcome);
    });
    Ok(Json(json!({ "job": id })))
}

pub(super) async fn candidates(state: Shared) -> Reply {
    let list = state.candidates.lock().clone();
    Ok(Json(json!({ "candidates": list })))
}

pub(super) async fn refresh_candidates(state: Shared) -> Reply {
    state
        .link
        .send(Command::ListCandidates)
        .map_err(|err| not_running(&err))?;
    Ok(empty())
}

pub(super) async fn playing_apps(state: Shared) -> Reply {
    let system = Arc::clone(&state.backends.system);
    let apps = blocking(move || Ok(system.playing_apps())).await?;
    Ok(Json(json!(apps)))
}
