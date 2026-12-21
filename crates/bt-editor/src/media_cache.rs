use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bt_core::file_cache::FileStamp;
use sha2::{Digest, Sha256};

use crate::download::hex;

pub(crate) fn source_stamp(path: &Path) -> Result<FileStamp, String> {
    FileStamp::read(path).map_err(|err| {
        tracing::debug!(path = %path.display(), "cached media source metadata: {err}");
        "The file isn't there anymore.".to_string()
    })
}

pub(crate) fn cache_key(stamp: &FileStamp, tag: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(stamp.size.to_le_bytes());
    for time in [Some(stamp.modified), stamp.created] {
        let (side, nanos) = match time.map(|time| time.duration_since(UNIX_EPOCH)) {
            Some(Ok(duration)) => (1, duration.as_nanos()),
            Some(Err(err)) => (2, err.duration().as_nanos()),
            None => (0, 0),
        };
        hash.update([side]);
        hash.update(nanos.to_le_bytes());
    }
    hash.update(tag.as_bytes());
    hash.update([0]);
    hash.update(stamp.path.as_os_str().as_encoded_bytes());
    hex(&hash.finalize())[..20].to_owned()
}

pub(crate) static PART_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn touch(path: &Path) {
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    pub files: u32,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheLimits {
    pub max_bytes: u64,
    pub max_age: Duration,
    pub part_age: Duration,
}

pub const PREVIEW_CACHE: CacheLimits = CacheLimits {
    max_bytes: 2 << 30,
    max_age: Duration::from_hours(168),
    part_age: Duration::from_hours(1),
};

pub(crate) fn prune_cache(
    cache_dir: &Path,
    limits: CacheLimits,
    keep: Option<&Path>,
    max_files: usize,
) -> Pruned {
    let mut pruned = Pruned::default();
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return pruned;
    };
    let now = SystemTime::now();
    let mut kept = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let ext = path.extension().map(std::ffi::OsStr::to_ascii_lowercase);
        let modified = meta.modified().unwrap_or(now);
        let age = now.duration_since(modified).unwrap_or_default();
        let protected = keep.is_some_and(|keep_path| keep_path == path);
        let stale = match ext.as_deref().and_then(|ext| ext.to_str()) {
            Some("part") if age < limits.part_age => continue,
            Some("part") => true,
            Some("mp4" | "peaks") => age > limits.max_age,
            _ => continue,
        };
        if stale && !protected {
            if std::fs::remove_file(&path).is_ok() {
                pruned.files += 1;
                pruned.bytes += meta.len();
            }
            continue;
        }
        kept.push((protected, modified, meta.len(), path));
    }
    kept.sort_by(|left, right| right.0.cmp(&left.0).then(right.1.cmp(&left.1)));
    let mut total = 0u64;
    let mut files = 0;
    for (protected, _, len, path) in kept {
        if (files >= max_files || total.saturating_add(len) > limits.max_bytes)
            && !protected
            && std::fs::remove_file(&path).is_ok()
        {
            pruned.files += 1;
            pruned.bytes += len;
            continue;
        }
        total = total.saturating_add(len);
        files += 1;
    }
    pruned
}
