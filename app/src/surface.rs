use bt_core::ipc::Page;
use pageframe::host::Url;
use serde::Deserialize;

pub const PAGEFRAME_PAGES: [&str; 5] = ["library", "welcome", "perf", "settings", "editor"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Pageframe,
    Wry,
}

#[must_use]
pub fn page_of(hash: &str) -> &str {
    let route = hash.trim_start_matches('#').trim_start_matches('/');
    let page = route.split(['?', '/']).next().unwrap_or_default();
    if page.is_empty() { "library" } else { page }
}

const WEBVIEW_PAGES: &[&str] = &[];

#[must_use]
pub fn engine_for(hash: &str) -> Engine {
    if WEBVIEW_PAGES.contains(&page_of(hash)) {
        Engine::Wry
    } else {
        Engine::Pageframe
    }
}

#[must_use]
pub fn engine_at_start(page: Page) -> Engine {
    engine_for(bt_ui::page_name(page))
}

#[must_use]
pub fn split_hash(url: &str) -> (&str, &str) {
    url.find('#').map_or((url, ""), |at| url.split_at(at))
}

#[must_use]
pub fn engine_url(start_url: &str, engine: Engine, shared: bool) -> String {
    let (head, hash) = split_hash(start_url);
    if !shared {
        return start_url.to_string();
    }
    let key = match engine {
        Engine::Pageframe => "only",
        Engine::Wry => "elsewhere",
    };
    let joiner = if head.contains('?') { '&' } else { '?' };
    format!("{head}{joiner}{key}={}{hash}", PAGEFRAME_PAGES.join(","))
}

#[must_use]
pub fn without_notices(url: &str) -> String {
    let (head, hash) = split_hash(url);
    let joiner = if head.contains('?') { '&' } else { '?' };
    format!("{head}{joiner}notices=0{hash}")
}

#[derive(Deserialize)]
struct Message {
    #[serde(rename = "type")]
    kind: String,
    hash: String,
}

const MAX_HASH: usize = 4096;

#[must_use]
pub fn page_message(text: &str) -> Option<String> {
    let message: Message = serde_json::from_str(text).ok()?;
    (message.kind == "page" && message.hash.starts_with('#') && message.hash.len() <= MAX_HASH)
        .then_some(message.hash)
}

#[must_use]
pub fn url_hash(url: &Url) -> Option<String> {
    let hash = format!("#{}", url.fragment()?);
    (hash.len() <= MAX_HASH).then_some(hash)
}

#[must_use]
pub fn set_hash_script(hash: &str) -> String {
    let quoted = serde_json::to_string(hash).unwrap_or_else(|_| String::from("\"#/library\""));
    format!("if (location.hash !== {quoted}) location.hash = {quoted};")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub to: Engine,
}

#[must_use]
pub fn next_engine(active: Engine, from: Engine, hash: &str) -> Option<Switch> {
    let wanted = engine_for(hash);
    (from == active && wanted != active).then_some(Switch { to: wanted })
}
