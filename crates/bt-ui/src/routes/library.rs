use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query as UrlQuery};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bt_core::ipc::Event;
use bt_library::{Clip, ClipPatch, Query, Sort};
use bt_num::saturate;
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, Reply, Shared, blocking, empty};
use crate::assets::{etag, unchanged};
use crate::util::{decode_base64, image_type};

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct ListParams {
    search: String,
    game: Option<String>,
    favorites: bool,
    sort: Option<Sort>,
    limit: u32,
    offset: u32,
}

pub(super) async fn list(state: Shared, UrlQuery(params): UrlQuery<ListParams>) -> Reply {
    let query = Query {
        search: params.search.trim().to_string(),
        game: params.game.filter(|name| !name.is_empty()),
        favorites_only: params.favorites,
        include_missing: true,
        sort: params.sort.unwrap_or_default(),
        limit: if params.limit == 0 {
            200
        } else {
            params.limit.min(1000)
        },
        offset: params.offset,
    };
    let library = Arc::clone(&state.backends.library);
    let limit = query.limit;
    let clips = blocking(move || library.list(&query)).await?;
    let more = saturate::<u32, _>(clips.len()) >= limit;
    Ok(Json(json!({ "clips": clips, "more": more })))
}

pub(super) async fn games(state: Shared) -> Reply {
    let library = Arc::clone(&state.backends.library);
    let games = blocking(move || library.games()).await?;
    Ok(Json(json!({ "games": games })))
}

pub(super) async fn find(state: &Shared, id: i64) -> Result<Clip, ApiError> {
    let library = Arc::clone(&state.backends.library);
    blocking(move || library.get(id))
        .await?
        .ok_or_else(|| ApiError::gone("That clip isn't in the library anymore."))
}

pub(super) async fn get_clip(state: Shared, Path(id): Path<i64>) -> Reply {
    let clip = find(&state, id).await?;
    Ok(Json(json!({ "clip": clip })))
}

pub(super) async fn patch_clip(
    state: Shared,
    Path(id): Path<i64>,
    Json(patch): Json<ClipPatch>,
) -> Reply {
    let library = Arc::clone(&state.backends.library);
    let clip = blocking(move || library.update(id, &patch)).await?;
    state.push(&Event::LibraryChanged);
    Ok(Json(json!({ "clip": clip })))
}

#[derive(Deserialize)]
pub(super) struct Rename {
    title: String,
}

pub(super) async fn rename(state: Shared, Path(id): Path<i64>, Json(body): Json<Rename>) -> Reply {
    let title = body.title.trim().to_string();
    if title.is_empty() {
        return Err(ApiError::bad("Type a name for the clip."));
    }
    let library = Arc::clone(&state.backends.library);
    let clip = blocking(move || library.rename(id, &title)).await?;
    state.push(&Event::LibraryChanged);
    Ok(Json(json!({ "clip": clip })))
}

pub(super) async fn delete_clip(state: Shared, Path(id): Path<i64>) -> Reply {
    let library = Arc::clone(&state.backends.library);
    blocking(move || library.delete(id)).await?;
    state.push(&Event::LibraryChanged);
    Ok(empty())
}

#[derive(Deserialize)]
pub(super) struct Ids {
    ids: Vec<i64>,
}

pub(super) async fn delete_many(state: Shared, Json(body): Json<Ids>) -> Reply {
    let library = Arc::clone(&state.backends.library);
    let (deleted, failed) = blocking(move || {
        let mut deleted = Vec::new();
        let mut failed = Vec::new();
        for id in body.ids {
            match library.delete(id) {
                Ok(()) => deleted.push(id),
                Err(err) => failed.push(json!({ "id": id, "error": err })),
            }
        }
        Ok((deleted, failed))
    })
    .await?;
    state.push(&Event::LibraryChanged);
    Ok(Json(json!({ "deleted": deleted, "failed": failed })))
}

pub(super) async fn reveal(state: Shared, Path(id): Path<i64>) -> Reply {
    let clip = find(&state, id).await?;
    let system = Arc::clone(&state.backends.system);
    blocking(move || system.reveal(&clip.path)).await?;
    Ok(empty())
}

pub(super) async fn notice(state: Shared) -> Reply {
    let library = Arc::clone(&state.backends.library);
    let notice = blocking(move || library.take_notice()).await?;
    Ok(Json(json!({ "notice": notice })))
}

pub(super) async fn scan(state: Shared) -> Reply {
    state.scan_requested.notify_one();
    Ok(empty())
}

fn image(bytes: Vec<u8>, request: &HeaderMap) -> Response {
    let tag = etag(&bytes);
    let headers = [
        (header::CACHE_CONTROL, "private, no-cache"),
        (header::VARY, "Cookie"),
        (header::ETAG, &tag),
    ];
    if unchanged(request, &tag) {
        (StatusCode::NOT_MODIFIED, headers).into_response()
    } else {
        (headers, [(header::CONTENT_TYPE, image_type(&bytes))], bytes).into_response()
    }
}

pub(super) async fn thumbnail(
    state: Shared,
    Path(id): Path<i64>,
    request: HeaderMap,
) -> Result<Response, ApiError> {
    let library = Arc::clone(&state.backends.library);
    if let Some(bytes) = blocking(move || library.thumbnail(id)).await? {
        return Ok(image(bytes, &request));
    }
    let clip = find(&state, id).await?;
    if clip.missing {
        return Err(ApiError::gone("No thumbnail yet."));
    }
    let permit = Arc::clone(&state.thumbnails)
        .acquire_owned()
        .await
        .map_err(|err| {
            tracing::debug!("thumbnail permit: {err}");
            ApiError::gone("No thumbnail yet.")
        })?;
    let editor = Arc::clone(&state.backends.editor);
    let library = Arc::clone(&state.backends.library);
    let at = (clip.facts.duration * 0.3).clamp(0.0, 5.0);
    let bytes = blocking(move || {
        let _permit = permit;
        if let Some(bytes) = library.thumbnail(id)? {
            return Ok(bytes);
        }
        if !editor.ffmpeg().found {
            return Err("No thumbnail yet.".into());
        }
        let bytes = editor.thumbnail(&clip.path, at, 480)?;
        library.set_thumbnail(id, &bytes)?;
        Ok(bytes)
    })
    .await
    .map_err(|err| {
        tracing::debug!("make a thumbnail for clip {id}: {}", err.message);
        ApiError::gone("No thumbnail yet.")
    })?;
    Ok(image(bytes, &request))
}

#[derive(Deserialize)]
pub(super) struct Upload {
    image: String,
}

pub(super) async fn upload_thumbnail(
    state: Shared,
    Path(id): Path<i64>,
    Json(body): Json<Upload>,
) -> Reply {
    let bytes = decode_base64(&body.image).map_err(ApiError::bad)?;
    if image_type(&bytes) == "application/octet-stream" || bytes.len() > 4 * 1024 * 1024 {
        return Err(ApiError::bad(
            "That thumbnail isn't a picture Backtrack can store.",
        ));
    }
    let library = Arc::clone(&state.backends.library);
    blocking(move || library.set_thumbnail(id, &bytes)).await?;
    Ok(empty())
}
