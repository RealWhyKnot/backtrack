use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

const POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; font-src 'self' data:; \
    object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

static ICON: LazyLock<(String, String)> = LazyLock::new(|| {
    let svg = bt_core::art::svg();
    let tag = etag(svg.as_bytes());
    (svg, tag)
});

pub(crate) fn etag(bytes: &[u8]) -> String {
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    format!("\"{:016x}\"", hash.finish())
}

pub(crate) fn unchanged(request: &HeaderMap, tag: &str) -> bool {
    request
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|candidate| {
            candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == tag
        })
}

fn find(path: &str) -> Option<(&'static str, &'static str, &'static str)> {
    if path == "icon.svg" {
        return Some(("image/svg+xml", ICON.0.as_str(), ICON.1.as_str()));
    }
    ASSETS
        .iter()
        .find(|(asset_path, _, _, _)| *asset_path == path)
        .map(|(_, kind, body, etag)| (*kind, *body, *etag))
}

fn respond(path: &str, request: &HeaderMap) -> Response {
    let Some((kind, body, etag)) = find(path) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let hashed = path
        .strip_suffix(".js")
        .and_then(|name| name.rsplit_once('-'))
        .is_some_and(|(_, hash)| {
            hash.len() == 8
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        });
    let cache = if hashed {
        "private, max-age=3600, immutable"
    } else {
        "private, no-cache"
    };
    let headers = [
        (header::CACHE_CONTROL, cache),
        (header::ETAG, etag),
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ];
    if unchanged(request, etag) {
        return (StatusCode::NOT_MODIFIED, headers).into_response();
    }
    (headers, [(header::CONTENT_TYPE, kind)], body).into_response()
}

pub(crate) async fn index(headers: HeaderMap) -> Response {
    respond("index.html", &headers)
}

pub(crate) async fn file(uri: Uri, headers: HeaderMap) -> Response {
    respond(uri.path().trim_start_matches('/'), &headers)
}
