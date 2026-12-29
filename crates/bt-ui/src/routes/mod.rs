mod editor;
mod events;
mod import;
mod library;
mod media;
mod perf;
mod settings;
mod subtitles;
mod system;

use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router, middleware};
use serde_json::{Value, json};

use crate::state::{AppState, INTERNAL_ERROR};

pub(crate) use events::run_background;

const EXPORT_BODY_LIMIT: usize = 256 * 1024 * 1024;
const THUMB_BODY_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) type Shared = axum::extract::State<Arc<AppState>>;

pub(crate) struct ApiError {
    status: StatusCode,
    message: String,
    extra: Option<Value>,
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            message: message.into(),
            extra: None,
        }
    }

    pub(crate) fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, message)
    }

    pub(crate) fn gone(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::NOT_FOUND, message)
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    pub(crate) fn with(mut self, extra: Value) -> ApiError {
        self.extra = Some(extra);
        self
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = json!({ "error": self.message });
        if let (Some(Value::Object(extra)), Some(map)) = (self.extra, body.as_object_mut()) {
            map.extend(extra);
        }
        (self.status, Json(body)).into_response()
    }
}

pub(crate) type Reply = Result<Json<Value>, ApiError>;

pub(crate) fn empty() -> Json<Value> {
    Json(json!({}))
}

pub(crate) async fn blocking<Output: Send + 'static>(
    work: impl FnOnce() -> Result<Output, String> + Send + 'static,
) -> Result<Output, ApiError> {
    off_thread(move || work().map_err(ApiError::bad)).await
}

pub(crate) async fn off_thread<Output: Send + 'static>(
    work: impl FnOnce() -> Result<Output, ApiError> + Send + 'static,
) -> Result<Output, ApiError> {
    tokio::task::spawn_blocking(work).await.map_err(|error| {
        tracing::error!("ui task failed: {error}");
        ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_ERROR)
    })?
}

async fn ffmpeg_status(state: &AppState) -> Result<crate::FfmpegStatus, ApiError> {
    let editor = Arc::clone(&state.backends.editor);
    blocking(move || Ok(editor.ffmpeg())).await
}

pub(crate) fn router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/", get(crate::assets::index))
        .route("/api/events", get(events::events))
        .route("/api/status", get(system::status))
        .route("/api/recorder/save", post(system::save_clip))
        .route("/api/recorder/pause", post(system::pause))
        .route("/api/recorder/resume", post(system::resume))
        .route("/api/system", get(system::info))
        .route("/api/audio/apps", get(system::playing_apps))
        .route("/api/perf", get(perf::perf))
        .route("/api/update/check", post(system::check_update))
        .route("/api/update/apply", post(system::apply_update))
        .route("/api/update/skip", post(system::skip_update))
        .route("/api/fonts", get(system::fonts))
        .route("/api/dialog", post(system::dialog))
        .route("/api/reveal", post(system::reveal))
        .route("/api/support", post(system::open_support))
        .route("/api/ffmpeg", get(system::ffmpeg))
        .route("/api/ffmpeg/download", post(system::download_ffmpeg))
        .route("/api/voice", get(system::voice))
        .route("/api/voice/download", post(system::download_voice))
        .route(
            "/api/detection/candidates",
            get(system::candidates).post(system::refresh_candidates),
        )
        .route(
            "/api/settings",
            get(settings::get_settings).put(settings::put_settings),
        )
        .route("/api/clips", get(library::list))
        .route("/api/clips/delete", post(library::delete_many))
        .route("/api/games", get(library::games))
        .route("/api/library/scan", post(library::scan))
        .route("/api/library/notice", post(library::notice))
        .route("/api/import/sources", get(import::sources))
        .route("/api/import/plan", post(import::plan))
        .route("/api/import", post(import::run))
        .route(
            "/api/clips/{id}",
            get(library::get_clip)
                .patch(library::patch_clip)
                .delete(library::delete_clip),
        )
        .route("/api/clips/{id}/rename", post(library::rename))
        .route("/api/clips/{id}/reveal", post(library::reveal))
        .route(
            "/api/clips/{id}/thumb",
            get(library::thumbnail)
                .post(library::upload_thumbnail)
                .layer(DefaultBodyLimit::max(THUMB_BODY_LIMIT)),
        )
        .route("/api/media/open", post(editor::open))
        .route("/api/peaks", get(editor::peaks))
        .route("/api/project", put(editor::save_project))
        .route("/api/export/options", post(editor::export_options))
        .route(
            "/api/export",
            post(editor::export).layer(DefaultBodyLimit::max(EXPORT_BODY_LIMIT)),
        )
        .route("/api/fast-trim", post(editor::fast_trim))
        .route("/api/subtitles", get(subtitles::status))
        .route("/api/subtitles/download", post(subtitles::download))
        .route("/api/subtitles/make", post(subtitles::make))
        .route("/api/subtitles/save", post(subtitles::save))
        .route("/api/subtitles/claim", post(subtitles::claim))
        .route("/api/jobs", get(editor::jobs))
        .route("/api/jobs/{id}", get(editor::job))
        .route("/api/jobs/{id}/cancel", post(editor::cancel_job))
        .route("/media/clip/{id}", get(media::clip))
        .route("/media/file", get(media::file))
        .route("/media/track", get(media::track))
        .fallback(get(crate::assets::file))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            crate::auth::guard,
        ))
        .with_state(state)
}
