use std::ffi::OsStr;
use std::path::Path;
use std::time::{Duration, SystemTime};

use bt_core::paths::AppPaths;
use bt_core::temp::{STALE_AFTER, Swept, sweep_dir};

pub(crate) const JOB_PREFIX: &str = "job-";
pub(crate) const DOWNLOAD_PREFIX: &str = ".download-";

pub(crate) fn remove_leftovers(paths: &AppPaths) -> Swept {
    let mut swept = Swept::default();
    swept.add(sweep_children(&paths.exports_tmp(), STALE_AFTER, |name| {
        name.to_str().is_some_and(|txt| txt.starts_with(JOB_PREFIX))
    }));
    let own = format!("{DOWNLOAD_PREFIX}{}", std::process::id());
    swept.add(sweep_children(&paths.ffmpeg_dir(), STALE_AFTER, |name| {
        name.to_str()
            .is_some_and(|txt| txt.starts_with(DOWNLOAD_PREFIX) && txt != own)
    }));
    if swept.files > 0 {
        tracing::info!(
            "removed {} files ({} bytes) left by an export or download that didn't finish",
            swept.files,
            swept.bytes
        );
    }
    swept
}

fn sweep_children(dir: &Path, min_age: Duration, ours: impl Fn(&OsStr) -> bool) -> Swept {
    let mut swept = Swept::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return swept;
    };
    for entry in entries.flatten() {
        if !ours(&entry.file_name()) || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = entry.path();
        let old = older_than(&path, min_age);
        swept.add(sweep_dir(&path, min_age, |_| true));
        if old {
            let _ = std::fs::remove_dir(&path);
        }
    }
    swept
}

fn older_than(path: &Path, age: Duration) -> bool {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .is_ok_and(|elapsed| elapsed >= age)
        })
}
