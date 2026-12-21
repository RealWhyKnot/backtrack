use std::ffi::OsStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub const PART_SUFFIX: &str = ".backtrack.part";
pub const STALE_AFTER: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub files: u32,
    pub bytes: u64,
}

impl Swept {
    pub fn add(&mut self, other: Swept) {
        self.files += other.files;
        self.bytes += other.bytes;
    }

    fn count(&mut self, bytes: u64) {
        self.files += 1;
        self.bytes += bytes;
    }
}

#[must_use]
pub fn part_path(out: &Path) -> PathBuf {
    let mut name = out.file_name().unwrap_or(out.as_os_str()).to_os_string();
    name.push(PART_SUFFIX);
    out.with_file_name(name)
}

#[must_use]
pub fn is_part_name(name: &OsStr) -> bool {
    let name = name.as_encoded_bytes();
    name.len() > PART_SUFFIX.len()
        && name[name.len() - PART_SUFFIX.len()..].eq_ignore_ascii_case(PART_SUFFIX.as_bytes())
}

pub fn remove_if_stale(path: &Path, min_age: Duration) -> Option<u64> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let age = SystemTime::now()
        .duration_since(meta.modified().ok()?)
        .unwrap_or_default();
    if age < min_age {
        return None;
    }
    let held = claim(path).ok()?;
    let removed = std::fs::remove_file(path);
    drop(held);
    match removed {
        Ok(()) => Some(meta.len()),
        Err(error) => {
            tracing::warn!("couldn't remove {}: {error}", path.display());
            None
        }
    }
}

pub fn remove_parts(paths: &[PathBuf], min_age: Duration) -> Swept {
    let mut swept = Swept::default();
    for path in paths {
        if path.file_name().is_some_and(is_part_name)
            && let Some(bytes) = remove_if_stale(path, min_age)
        {
            tracing::info!("removed unfinished file {}", path.display());
            swept.count(bytes);
        }
    }
    swept
}

pub fn sweep_dir(dir: &Path, min_age: Duration, ours: impl Fn(&OsStr) -> bool) -> Swept {
    let mut swept = Swept::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return swept;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !ours(&name) || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        if let Some(bytes) = remove_if_stale(&entry.path(), min_age) {
            swept.count(bytes);
        }
    }
    swept
}

#[cfg(windows)]
fn claim(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_DELETE: u32 = 0x4;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(windows))]
fn claim(path: &Path) -> std::io::Result<File> {
    File::open(path)
}
