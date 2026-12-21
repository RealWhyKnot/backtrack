use serde::Deserialize;

pub const DEFAULT_FEED: &str =
    "https://api.github.com/repos/RealWhyKnot/backtrack/releases?per_page=20";
pub const FEED_VARIABLE: &str = "BACKTRACK_UPDATE_FEED";
pub(crate) const FEED_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Asset {
    pub name: String,
    #[serde(default)]
    pub size: u64,
    pub browser_download_url: String,
    #[serde(default)]
    pub state: Option<String>,
}

impl Asset {
    pub fn usable(&self) -> bool {
        self.state
            .as_deref()
            .is_none_or(|state| state == "uploaded")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

impl Release {
    pub(crate) fn asset(&self, name: &str) -> Option<&Asset> {
        self.assets
            .iter()
            .find(|asset| asset.name == name && asset.usable())
    }
}

#[must_use]
pub fn feed_url() -> String {
    feed_url_from(std::env::var(FEED_VARIABLE).ok().as_deref())
}

pub(crate) fn feed_url_from(value: Option<&str>) -> String {
    match value.map(str::trim) {
        Some(url) if !url.is_empty() && on_this_pc(url) => url.to_string(),
        Some(url) if !url.is_empty() => {
            tracing::warn!("ignoring {FEED_VARIABLE} because {url} isn't on this PC");
            DEFAULT_FEED.to_string()
        }
        _ => DEFAULT_FEED.to_string(),
    }
}

pub(crate) fn parse_feed(text: &str) -> Result<Vec<Release>, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('[') {
        serde_json::from_str(text).map_err(|error| format!("the release list isn't valid: {error}"))
    } else {
        serde_json::from_str(text)
            .map(|release| vec![release])
            .map_err(|error| format!("the release list isn't valid: {error}"))
    }
}

fn split_url(url: &str) -> Option<(&str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    Some((scheme, &rest[..end], &rest[end..]))
}

fn host(authority: &str) -> Option<String> {
    if authority.is_empty() || authority.contains(['@', '\\']) {
        return None;
    }
    let lower = authority.to_ascii_lowercase();
    if lower.starts_with('[') {
        lower
            .split(']')
            .next()
            .map(|host_part| format!("{host_part}]"))
    } else {
        lower.split(':').next().map(str::to_string)
    }
}

fn on_this_pc(url: &str) -> bool {
    let Some((scheme, authority, _)) = split_url(url) else {
        return false;
    };
    matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        && host(authority).is_some_and(|hostname| {
            matches!(hostname.as_str(), "127.0.0.1" | "localhost" | "[::1]")
        })
}

pub(crate) fn url_allowed(url: &str) -> bool {
    let Some((scheme, authority, _)) = split_url(url) else {
        return false;
    };
    match scheme.to_ascii_lowercase().as_str() {
        "https" => host(authority).is_some_and(|hostname| !hostname.is_empty()),
        "http" => on_this_pc(url),
        _ => false,
    }
}

pub(crate) fn redirect_target(from: &str, location: &str) -> Option<String> {
    let location = location.trim();
    let (scheme, authority, path) = split_url(from)?;
    let lower = location.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(location.to_string());
    }
    if location.starts_with("//") {
        return Some(format!("{scheme}:{location}"));
    }
    if location.starts_with('/') {
        return Some(format!("{scheme}://{authority}{location}"));
    }
    if location.is_empty() || location.contains("://") {
        return None;
    }
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    let dir = &path[..path.rfind('/').map_or(0, |index| index + 1)];
    let dir = if dir.is_empty() { "/" } else { dir };
    Some(format!("{scheme}://{authority}{dir}{location}"))
}
