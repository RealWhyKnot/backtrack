use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Query, Request};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::Response;
use serde::Deserialize;
use tower_http::services::ServeFile;

use super::{ApiError, Shared, blocking};
use crate::win::is_video_path;

fn mime_for(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("mov") => "video/quicktime",
        _ => "application/octet-stream",
    }
}

pub(super) async fn serve(path: PathBuf, mut req: Request) -> Result<Response, ApiError> {
    let metadata = tokio::fs::metadata(&path)
        .await
        .map_err(|error| media_error(&path, &error))?;
    if !metadata.is_file() {
        return Err(ApiError::gone("That video file isn't there anymore."));
    }
    if req.method() == Method::HEAD {
        req.headers_mut().remove(header::RANGE);
    }
    let mime = mime_for(&path);
    let mut response = if metadata.len() == 0 && req.headers().contains_key(header::RANGE) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_RANGE, HeaderValue::from_static("bytes */0"));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
        headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        response
    } else {
        let response = ServeFile::new(&path)
            .try_call(req)
            .await
            .map_err(|error| media_error(&path, &error))?;
        if response.status() == StatusCode::NOT_FOUND {
            return Err(ApiError::gone("That video file isn't there anymore."));
        }
        response.map(Body::new)
    };
    let typed = response.status().is_success() && mime != "application/octet-stream";
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if typed {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    }
    Ok(response)
}

fn media_error(path: &std::path::Path, error: &std::io::Error) -> ApiError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::NotFound
            | std::io::ErrorKind::NotADirectory
            | std::io::ErrorKind::PermissionDenied
    ) {
        return ApiError::gone("That video file isn't there anymore.");
    }
    tracing::warn!(path = %path.display(), %error, "couldn't read media");
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Backtrack couldn't read the video file.",
    )
}

pub(super) async fn clip(
    state: Shared,
    Path(id): Path<i64>,
    req: Request,
) -> Result<Response, ApiError> {
    let path = if let Some(cached) = state.cached_clip_path(id) {
        cached
    } else {
        let clip = super::library::find(&state, id).await?;
        state.cache_clip_path(id, clip.path.clone());
        clip.path
    };
    let result = serve(path, req).await;
    if result
        .as_ref()
        .is_err_and(|err| err.status == StatusCode::NOT_FOUND)
    {
        state.invalidate_clip_path(id);
    }
    result
}

#[derive(Deserialize)]
pub(super) struct FileParams {
    path: PathBuf,
}

pub(super) async fn file(
    Query(params): Query<FileParams>,
    req: Request,
) -> Result<Response, ApiError> {
    if !params.path.is_absolute() || !is_video_path(&params.path) {
        return Err(ApiError::bad("Only video files can be played here."));
    }
    serve(params.path, req).await
}

#[derive(Deserialize)]
pub(super) struct TrackParams {
    path: PathBuf,
    track: u32,
}

pub(super) async fn track(
    state: Shared,
    Query(params): Query<TrackParams>,
    req: Request,
) -> Result<Response, ApiError> {
    let info = super::editor::media_info(&state.0, &params.path).await?;
    let editor = Arc::clone(&state.backends.editor);
    let file = blocking(move || editor.audio_track(&info, params.track)).await?;
    serve(file, req).await
}
