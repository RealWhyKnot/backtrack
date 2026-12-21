use std::fs::{File, FileTimes, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use bt_core::temp::part_path;
use bt_num::saturate;
use sha2::{Digest, Sha256};

const COPY_MISMATCH: &str =
    "The copy didn't match the original, so the original was kept. Try again.";

pub trait Files: Sync {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
}

pub struct RealFiles;

#[cfg(windows)]
impl Files for RealFiles {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{MOVE_FILE_FLAGS, MoveFileExW};
        use windows::core::PCWSTR;
        let wide =
            |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain(Some(0)).collect() };
        let (from, to) = (wide(from), wide(to));
        // SAFETY: both paths are NUL-terminated wide strings that outlive the call.
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(|err| io::Error::from_raw_os_error(err.code().0 & 0xffff))
    }
}

#[cfg(not(windows))]
impl Files for RealFiles {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.exists() {
            return Err(io::Error::from(ErrorKind::AlreadyExists));
        }
        std::fs::rename(from, to)
    }
}

pub(super) enum CopyError {
    Cancelled,
    Io(io::Error),
    SizeChanged,
}

impl From<io::Error> for CopyError {
    fn from(err: io::Error) -> Self {
        CopyError::Io(err)
    }
}

pub(super) struct Part {
    path: PathBuf,
    keep: bool,
}

impl Part {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn keep(mut self) {
        self.keep = true;
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn open_part(dest: &Path) -> io::Result<(File, PathBuf)> {
    let name = dest
        .file_name()
        .map(|file| file.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut last = io::Error::from(ErrorKind::AlreadyExists);
    for attempt in 0..100 {
        let part = match attempt {
            0 => part_path(dest),
            suffix => part_path(&dest.with_file_name(format!("{name}.{suffix}"))),
        };
        match OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(file) => return Ok((file, part)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => last = err,
            Err(err) => return Err(err),
        }
    }
    Err(last)
}

pub(super) fn open_part_file(dest: &Path) -> io::Result<Part> {
    let (file, path) = open_part(dest)?;
    drop(file);
    Ok(Part { path, keep: false })
}

pub(super) fn file_times(meta: &std::fs::Metadata) -> FileTimes {
    let mut times = FileTimes::new();
    if let Ok(time) = meta.modified() {
        times = times.set_modified(time);
    }
    if let Ok(time) = meta.accessed() {
        times = times.set_accessed(time);
    }
    #[cfg(windows)]
    if let Ok(time) = meta.created() {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(time);
    }
    times
}

fn open_source(source: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
        options.share_mode(FILE_SHARE_READ.0);
    }
    options.open(source)
}

fn read_some(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match file.read(buf) {
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

fn hash_file(path: &Path, buf: &mut [u8], cancel: &AtomicBool) -> Result<Sha256, CopyError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(CopyError::Cancelled);
        }
        match read_some(&mut file, buf)? {
            0 => return Ok(hasher),
            read => hasher.update(&buf[..read]),
        }
    }
}

pub(super) fn copy_verified(
    source: &Path,
    dest: &Path,
    buf: &mut [u8],
    on_bytes: &mut dyn FnMut(u64),
    cancel: &AtomicBool,
) -> Result<Part, CopyError> {
    let mut input = open_source(source)?;
    let meta = input.metadata()?;
    let (mut output, part) = open_part(dest)?;
    let part = Part {
        path: part,
        keep: false,
    };
    let mut hasher = Sha256::new();
    let mut copied = 0u64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(CopyError::Cancelled);
        }
        let read = match read_some(&mut input, buf)? {
            0 => break,
            read => read,
        };
        output.write_all(&buf[..read])?;
        hasher.update(&buf[..read]);
        copied += saturate::<u64, _>(read);
        on_bytes(saturate::<u64, _>(read));
    }
    output.flush()?;
    output.set_times(file_times(&meta))?;
    output.sync_all()?;
    let written = output.metadata()?.len();
    drop(output);
    let after = input.metadata()?;
    drop(input);
    if copied != meta.len() || written != meta.len() || after.len() != meta.len() {
        return Err(CopyError::SizeChanged);
    }
    let mismatch = || CopyError::Io(io::Error::new(ErrorKind::InvalidData, COPY_MISMATCH));
    if after.modified().ok() != meta.modified().ok() {
        return Err(mismatch());
    }
    if hash_file(part.path(), buf, cancel)?.finalize() != hasher.finalize() {
        return Err(mismatch());
    }
    Ok(part)
}

pub(super) fn is_cross_device(err: &io::Error) -> bool {
    err.kind() == ErrorKind::CrossesDevices || err.raw_os_error() == Some(17)
}

pub(super) fn is_in_use(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(32 | 33))
}
