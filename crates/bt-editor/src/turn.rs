use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::proc::CANCELED;

const WAIT_STEP: Duration = Duration::from_millis(250);

pub(crate) enum Turn {
    Ready,
    Mine(Busy),
}

pub(crate) struct Busy {
    file: Option<File>,
    path: PathBuf,
}

impl Busy {
    pub(crate) fn report(&self, fraction: f64) {
        let Some(mut file) = self.file.as_ref() else {
            return;
        };
        let text = format!("{:.3}", fraction.clamp(0.0, 1.0));
        let _ = file
            .seek(SeekFrom::Start(0))
            .and_then(|_| file.write_all(text.as_bytes()));
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if cfg!(not(windows)) && self.file.take().is_some() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub(crate) fn marker(target: &Path) -> PathBuf {
    target.with_extension("busy")
}

pub(crate) fn take_turn(
    target: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Turn, String> {
    let path = marker(target);
    loop {
        if target.is_file() {
            return Ok(Turn::Ready);
        }
        match hold(&path) {
            Ok(file) => {
                let busy = Busy {
                    file: Some(file),
                    path,
                };
                if target.is_file() {
                    return Ok(Turn::Ready);
                }
                return Ok(Turn::Mine(busy));
            }
            Err(err) if !is_busy(&err) => {
                tracing::debug!("couldn't mark {} as busy: {err}", path.display());
                return Ok(Turn::Mine(Busy { file: None, path }));
            }
            Err(_) => {}
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELED.into());
        }
        if let Some(fraction) = read_progress(&path) {
            progress(fraction);
        }
        std::thread::sleep(WAIT_STEP);
    }
}

fn read_progress(path: &Path) -> Option<f64> {
    let mut text = String::new();
    File::open(path).ok()?.read_to_string(&mut text).ok()?;
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|frac| frac.is_finite())
        .map(|frac| frac.clamp(0.0, 1.0))
}

#[cfg(windows)]
fn hold(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_DELETE: u32 = 0x4;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
}

#[cfg(not(windows))]
fn hold(path: &Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
}

fn is_busy(err: &std::io::Error) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    matches!(
        err.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
    ) || err.kind() == std::io::ErrorKind::AlreadyExists
}
