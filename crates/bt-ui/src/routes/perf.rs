use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;
use bt_core::perf::unix_ms;
use serde_json::json;

use super::{ApiError, Reply, Shared, blocking};

pub(super) async fn perf(state: Shared) -> Reply {
    let shared = Arc::clone(&state.0);
    let body = blocking(move || {
        let settings = shared.settings();
        let debug = settings.general.debug_mode();
        if !debug.on {
            return Ok(None);
        }
        shared.link.watch_perf();
        let window = bt_core::perf::current();
        let status = shared.link.status();
        Ok(Some(json!({
            "at_ms": unix_ms(),
            "debug": debug,
            "running": status.is_some(),
            "status": status,
            "recorder": shared.link.perf(),
            "window": { "process": window },
            "config": {
                "buffer_seconds": settings.buffer.seconds,
                "keep_after_game_s": settings.buffer.keep_after_game_s,
                "storage": settings.buffer.storage,
                "fps": settings.capture.fps,
            },
        })))
    })
    .await?;
    body.map(Json)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "Debug mode is off."))
}
