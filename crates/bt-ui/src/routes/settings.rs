use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;
use bt_core::ipc::Command;
use bt_core::settings::Settings;
use serde_json::{Value, json};

use super::{ApiError, Reply, Shared, blocking};

pub(super) async fn get_settings(state: Shared) -> Reply {
    let path = state.paths.settings();
    let (settings, load_error) = blocking(move || {
        Ok(match Settings::load(&path) {
            Ok(loaded) => (loaded, None),
            Err(err) => (Settings::default(), Some(err)),
        })
    })
    .await?;
    Ok(Json(json!({
        "settings": settings,
        "load_error": load_error,
        "default_clips_folder": bt_core::paths::default_clips_dir(),
        "invalid": [],
        "debug": settings.general.debug_mode(),
    })))
}

pub(super) async fn put_settings(state: Shared, Json(value): Json<Value>) -> Reply {
    let settings: Settings = serde_json::from_value(value).map_err(|err| {
        ApiError::bad(format!("Some settings have the wrong kind of value: {err}"))
    })?;
    let invalid = settings.validate();
    if !invalid.is_empty() {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Some settings need fixing.",
        )
        .with(json!({ "invalid": invalid })));
    }
    let shared = Arc::clone(&state.0);
    let saved = settings.clone();
    blocking(move || {
        let _write = shared.settings_write.lock();
        settings.save(&shared.paths.settings())?;
        shared.backends.editor.refresh(&settings);
        Ok(())
    })
    .await?;
    let note = match state.link.send(Command::ReloadSettings) {
        Ok(()) => Value::Null,
        Err(_) => {
            json!("Saved. The recorder isn't running, so it picks these up next time it starts.")
        }
    };
    state.emit_json(&json!({ "type": "settings_changed" }));
    let debug = saved.general.debug_mode();
    Ok(Json(
        json!({ "settings": saved, "note": note, "invalid": [], "debug": debug }),
    ))
}
