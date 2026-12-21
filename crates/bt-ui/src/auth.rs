use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use serde_json::json;

use crate::state::AppState;
use crate::util::same_secret;

pub(crate) fn cookie_name(port: u16) -> String {
    format!("bt_{port}")
}

fn query_token(req: &Request) -> Option<&str> {
    req.uri()
        .query()?
        .split('&')
        .find_map(|pair| pair.strip_prefix("t="))
}

fn cookie_token<'req>(req: &'req Request, name: &str) -> Option<&'req str> {
    req.headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|header_value| header_value.to_str().ok())
        .flat_map(|header_str| header_str.split(';'))
        .find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name).then_some(value)
        })
}

fn refuse(status: StatusCode, message: &str, page: bool) -> Response {
    let headers = [(header::CACHE_CONTROL, "no-store")];
    if page {
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>Backtrack</title>\
             <body style=\"font:14px system-ui;background:#111318;color:#d9dde5;padding:40px\">{message}</body>"
        );
        (status, headers, Html(body)).into_response()
    } else {
        (status, headers, axum::Json(json!({ "error": message }))).into_response()
    }
}

pub(crate) async fn guard(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let host_ok = req
        .headers()
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .is_some_and(|host| host == format!("127.0.0.1:{}", state.port));
    let page = req.uri().path() == "/";
    if !host_ok {
        return refuse(
            StatusCode::FORBIDDEN,
            "This address only works on this PC.",
            page,
        );
    }
    let other_site = req
        .headers()
        .get("sec-fetch-site")
        .is_some_and(|site| site != "same-origin" && site != "none");
    let other_origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|origin| origin.to_str().ok())
        .is_some_and(|origin| origin != format!("http://127.0.0.1:{}", state.port));
    if other_site || other_origin {
        return refuse(
            StatusCode::FORBIDDEN,
            "Requests from other sites are blocked.",
            page,
        );
    }
    let name = cookie_name(state.port);
    let by_query = page
        && req.method() == Method::GET
        && query_token(&req).is_some_and(|tok| same_secret(tok, &state.token));
    let by_cookie = cookie_token(&req, &name).is_some_and(|tok| same_secret(tok, &state.token));
    if !by_query && !by_cookie {
        return refuse(
            StatusCode::UNAUTHORIZED,
            "This page only opens from Backtrack. Use the tray icon to open the library.",
            page,
        );
    }
    let mutating = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if mutating {
        let json = req
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|ct| ct.to_str().ok())
            .is_some_and(|ct| {
                ct.trim_start()
                    .to_ascii_lowercase()
                    .starts_with("application/json")
            });
        if !json {
            return refuse(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Send this request as JSON.",
                false,
            );
        }
    }
    if !by_query {
        let api = req.uri().path().starts_with("/api/");
        let mut response = next.run(req).await;
        if api {
            response
                .headers_mut()
                .entry(header::CACHE_CONTROL)
                .or_insert(HeaderValue::from_static("no-store"));
        }
        return response;
    }
    let mut response = Redirect::to(&without_token(req.uri())).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    let cookie = format!("{name}={}; Path=/; HttpOnly; SameSite=Strict", state.token);
    if let Ok(value) = HeaderValue::from_str(&cookie) {
        headers.append(header::SET_COOKIE, value);
    }
    response
}

fn without_token(uri: &Uri) -> String {
    let rest: Vec<&str> = uri
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty() && !pair.starts_with("t="))
        .collect();
    if rest.is_empty() {
        uri.path().to_string()
    } else {
        format!("{}?{}", uri.path(), rest.join("&"))
    }
}
