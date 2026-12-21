use std::sync::Arc;

use axum::Json;
use bt_core::ipc::Event;
use bt_library::import::{ImportItem, ImportMode, ImportProgress};
use bt_num::int_to_f64;
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, Reply, Shared, blocking};
use crate::state::{JobKind, Throttle};

pub(super) async fn sources(state: Shared) -> Reply {
    let shared = Arc::clone(&state.0);
    let response = blocking(move || {
        let settings = shared.settings();
        shared.backends.library.import_sources(&settings)
    })
    .await?;
    Ok(Json(json!(response)))
}

#[derive(Deserialize)]
pub(super) struct PlanBody {
    items: Vec<ImportItem>,
}

pub(super) async fn plan(state: Shared, Json(body): Json<PlanBody>) -> Reply {
    if body.items.is_empty() {
        return Err(ApiError::bad("Pick a folder or some videos to import."));
    }
    let shared = Arc::clone(&state.0);
    let (plan, clips_dir) = blocking(move || {
        let settings = shared.settings();
        let plan = shared
            .backends
            .library
            .import_plan(&settings, &body.items)?;
        Ok((plan, settings.library.clips_dir()))
    })
    .await?;
    Ok(Json(json!({ "plan": plan, "clips_dir": clips_dir })))
}

#[derive(Deserialize)]
pub(super) struct RunBody {
    items: Vec<ImportItem>,
    #[serde(default)]
    mode: ImportMode,
}

fn fraction(prog: &ImportProgress) -> f64 {
    match (prog.bytes_total, prog.files_total) {
        (0, 0) => 0.0,
        (0, files) => int_to_f64(prog.files_done) / int_to_f64(files),
        (bytes, _) => int_to_f64(prog.bytes_done) / int_to_f64(bytes),
    }
}

pub(super) async fn run(state: Shared, Json(body): Json<RunBody>) -> Reply {
    if body.items.is_empty() {
        return Err(ApiError::bad("Pick a folder or some videos to import."));
    }
    let (id, cancel) = match state.exclusive_job(JobKind::Import) {
        Ok(job) => job,
        Err(running) => return Ok(Json(json!({ "job": running, "already_running": true }))),
    };
    let shared = Arc::clone(&state.0);
    let guard = state.guard_job(id);
    tokio::task::spawn_blocking(move || {
        let settings = shared.settings();
        let throttle = Throttle::new();
        let progress = |prog: &ImportProgress| {
            let frac = fraction(prog);
            if throttle.ready(frac) {
                shared.job_progress(id, frac);
                shared.emit_json(&json!({
                    "type": "import_progress",
                    "job": id,
                    "files_done": prog.files_done,
                    "files_total": prog.files_total,
                    "bytes_done": prog.bytes_done,
                    "bytes_total": prog.bytes_total,
                    "current": prog.current,
                }));
            }
        };
        let outcome =
            shared
                .backends
                .library
                .import(&settings, &body.items, body.mode, &progress, &cancel);
        let changed = outcome
            .as_ref()
            .is_ok_and(|report| report.moved + report.copied > 0);
        let outcome = outcome.and_then(|report| {
            serde_json::to_string(&report)
                .map_err(|err| format!("Couldn't encode the import result: {err}"))
        });
        if changed {
            shared.push(&Event::LibraryChanged);
        }
        guard.finish(outcome);
    });
    Ok(Json(json!({ "job": id })))
}
