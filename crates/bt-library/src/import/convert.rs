use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::layout::is_steam_manifest;
use crate::files::is_video_file;

pub trait ClipConverter: Send + Sync {
    fn available(&self) -> bool;
    fn convert_to_mp4(&self, source: &Path, dest: &Path, cancel: &AtomicBool)
    -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopConverter;

impl ClipConverter for NoopConverter {
    fn available(&self) -> bool {
        false
    }

    fn convert_to_mp4(&self, _: &Path, _: &Path, _: &AtomicBool) -> Result<(), String> {
        Err("No video converter is available.".into())
    }
}

#[must_use]
pub fn needs_conversion(path: &Path) -> bool {
    if is_steam_manifest(path) {
        return true;
    }
    is_video_file(path)
        && !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
}
