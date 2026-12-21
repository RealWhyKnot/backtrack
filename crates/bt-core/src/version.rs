pub const VERSION: &str = env!("BACKTRACK_BUILD_VERSION");

#[must_use]
pub fn is_release() -> bool {
    is_release_version(VERSION)
}

#[must_use]
pub fn is_release_version(version: &str) -> bool {
    match version.split_once('-') {
        None => true,
        Some((_, suffix)) => suffix.eq_ignore_ascii_case("beta"),
    }
}
