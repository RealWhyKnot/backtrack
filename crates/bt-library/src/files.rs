use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use bt_core::paths::sanitize_name;
use bt_core::time::{CLIP_FORMAT, Civil, clip_stamp};
use bt_num::saturate;

pub(crate) const VIDEO_EXTENSIONS: [&str; 8] =
    ["mp4", "mkv", "mov", "webm", "avi", "flv", "ts", "m4v"];

pub(crate) const DESKTOP_FOLDER: &str = "Desktop";

const STAMP_LEN: usize = 19;

pub(crate) fn is_video_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            VIDEO_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
        })
}

pub(crate) fn clip_folder(game: Option<&str>) -> String {
    match game.map(str::trim) {
        Some(name) if !name.is_empty() => sanitize_name(name),
        _ => DESKTOP_FOLDER.to_string(),
    }
}

pub(crate) fn stamp_text(created: i64) -> String {
    clip_stamp(created)
}

pub(crate) fn clip_path(clips_dir: &Path, game: Option<&str>, created: i64) -> PathBuf {
    let folder = clip_folder(game);
    let name = format!("{} {}.mp4", folder, stamp_text(created));
    unique_path(clips_dir.join(&folder).join(name), None)
}

pub(crate) fn unique_path(path: PathBuf, current: Option<&Path>) -> PathBuf {
    let taken = |candidate: &Path| {
        candidate.exists() && !current.is_some_and(|cur| same_path(cur, candidate))
    };
    if !taken(&path) {
        return path;
    }
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    (2..10_000)
        .map(|suffix| {
            let name = match &ext {
                Some(ext) => format!("{stem} ({suffix}).{ext}"),
                None => format!("{stem} ({suffix})"),
            };
            path.with_file_name(name)
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or(path)
}

pub(crate) fn path_key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    path_key(left) == path_key(right)
}

pub(crate) fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn path_text(path: &Path) -> String {
    absolute(path).to_string_lossy().into_owned()
}

pub(crate) fn file_name_text(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(crate) fn mtime_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| saturate::<i64, _>(elapsed.as_millis()))
}

pub(crate) fn stamp_from_name(stem: &str) -> Option<i64> {
    let chars: Vec<(usize, char)> = stem.char_indices().collect();
    if chars.len() < STAMP_LEN {
        return None;
    }
    (0..=chars.len() - STAMP_LEN).rev().find_map(|idx| {
        let start = chars[idx].0;
        let end = chars.get(idx + STAMP_LEN).map_or(stem.len(), |item| item.0);
        Civil::parse(&stem[start..end], CLIP_FORMAT)?.unix()
    })
}

pub(crate) fn is_hidden(name: &str, meta: &std::fs::Metadata) -> bool {
    name.starts_with('.') || hidden_attribute(meta)
}

#[cfg(windows)]
fn hidden_attribute(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    meta.file_attributes() & (HIDDEN | SYSTEM) != 0
}

#[cfg(not(windows))]
fn hidden_attribute(_: &std::fs::Metadata) -> bool {
    false
}
