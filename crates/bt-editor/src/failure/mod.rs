use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::proc::{CANCELED, RunError, TOO_LONG, failure};

const KEPT_LINES: usize = 6;
const LINE_CHARS: usize = 240;
const KEPT_CONTEXTS: usize = 64;
const CONTEXT_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Failure {
    Canceled,
    DiskFull {
        path: PathBuf,
    },
    NotWritable {
        path: PathBuf,
    },
    FolderMissing {
        path: PathBuf,
    },
    InUse {
        path: PathBuf,
    },
    SourceGone {
        path: PathBuf,
    },
    FfmpegMissing {
        path: PathBuf,
    },
    FfmpegFailed {
        code: Option<i32>,
        lines: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        contexts: Vec<String>,
    },
    FfmpegCrashed {
        code: i32,
        lines: Vec<String>,
    },
    TooLong,
    Other {
        message: String,
    },
}

impl Failure {
    pub fn other(message: impl Into<String>) -> Failure {
        Failure::Other {
            message: message.into(),
        }
    }

    #[must_use]
    pub fn is_canceled(&self) -> bool {
        matches!(self, Failure::Canceled)
    }

    pub fn blames_encoder(&self, encoder: &str) -> bool {
        match self {
            Failure::FfmpegCrashed { .. } => true,
            Failure::FfmpegFailed {
                lines, contexts, ..
            } => contexts
                .iter()
                .map(String::as_str)
                .chain(lines.iter().flat_map(|line| log_contexts(line)))
                .any(|ctx| names_encoder(ctx, encoder)),
            _ => false,
        }
    }

    pub fn details(&self) -> Option<String> {
        let (code, lines) = match self {
            Failure::FfmpegFailed { code, lines, .. } => (code.map(exit_code), lines),
            Failure::FfmpegCrashed { code, lines } => (Some(exit_code(*code)), lines),
            _ => return None,
        };
        let mut text = self.to_string();
        if let Some(code) = code {
            text.push_str("\nExit code: ");
            text.push_str(&code);
        }
        if !lines.is_empty() {
            text.push_str("\n\n");
            text.push_str(&lines.join("\n"));
        }
        Some(text)
    }

    #[must_use]
    pub fn from_io(error: &io::Error, path: &Path, what: &str) -> Failure {
        known_io(error, path).unwrap_or_else(|| Failure::other(format!("{what}: {error}")))
    }

    pub(crate) fn from_run(error: RunError, source: &Path, output: &Path) -> Failure {
        match error {
            RunError::Canceled => Failure::Canceled,
            RunError::TooLong => Failure::TooLong,
            RunError::Start { program, error, .. } if error.kind() == io::ErrorKind::NotFound => {
                Failure::FfmpegMissing { path: program }
            }
            err @ RunError::Start { .. } => Failure::other(String::from(err)),
            RunError::Failed { code, stderr, .. } => from_ffmpeg(code, &stderr, source, output),
        }
    }
}

fn known_io(error: &io::Error, path: &Path) -> Option<Failure> {
    let path = path.to_path_buf();
    let found = match error.raw_os_error() {
        Some(DISK_FULL | HANDLE_DISK_FULL) => Failure::DiskFull { path },
        Some(SHARING_VIOLATION | LOCK_VIOLATION | USER_MAPPED_FILE) => Failure::InUse { path },
        Some(ACCESS_DENIED) if in_use(&path) => Failure::InUse { path },
        Some(ACCESS_DENIED | WRITE_PROTECT) => Failure::NotWritable { path },
        Some(
            FILE_NOT_FOUND | PATH_NOT_FOUND | INVALID_DRIVE | NOT_READY | BAD_NETPATH
            | BAD_NET_NAME | DEV_NOT_EXIST,
        ) => Failure::FolderMissing { path },
        _ => match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Failure::DiskFull { path },
            io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
                Failure::NotWritable { path }
            }
            io::ErrorKind::NotFound => Failure::FolderMissing { path },
            io::ErrorKind::ResourceBusy | io::ErrorKind::ExecutableFileBusy => {
                Failure::InUse { path }
            }
            _ => return None,
        },
    };
    Some(found)
}

const FILE_NOT_FOUND: i32 = 2;
const PATH_NOT_FOUND: i32 = 3;
const ACCESS_DENIED: i32 = 5;
const INVALID_DRIVE: i32 = 15;
const WRITE_PROTECT: i32 = 19;
const NOT_READY: i32 = 21;
const SHARING_VIOLATION: i32 = 32;
const LOCK_VIOLATION: i32 = 33;
const HANDLE_DISK_FULL: i32 = 39;
const BAD_NETPATH: i32 = 53;
const DEV_NOT_EXIST: i32 = 55;
const BAD_NET_NAME: i32 = 67;
const DISK_FULL: i32 = 112;
const USER_MAPPED_FILE: i32 = 1224;

fn in_use(path: &Path) -> bool {
    open_alone(path).is_err_and(|err| {
        matches!(
            err.raw_os_error(),
            Some(SHARING_VIOLATION | LOCK_VIOLATION | USER_MAPPED_FILE)
        )
    })
}

#[cfg(windows)]
fn open_alone(path: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
}

#[cfg(not(windows))]
fn open_alone(path: &Path) -> io::Result<std::fs::File> {
    std::fs::File::open(path)
}

fn source_gone(source: &Path) -> bool {
    !source.as_os_str().is_empty()
        && std::fs::metadata(source).is_err_and(|err| {
            err.kind() == io::ErrorKind::NotFound
                || matches!(
                    err.raw_os_error(),
                    Some(
                        PATH_NOT_FOUND
                            | INVALID_DRIVE
                            | NOT_READY
                            | BAD_NETPATH
                            | BAD_NET_NAME
                            | DEV_NOT_EXIST
                    )
                )
        })
}

pub(crate) fn is_crash(code: i32) -> bool {
    code == ABORT || code.cast_unsigned() >> 28 == 0xC
}

const ABORT: i32 = 3;

fn exit_code(code: i32) -> String {
    if is_crash(code) && code != ABORT {
        format!("0x{:08X}", code.cast_unsigned())
    } else {
        code.to_string()
    }
}

fn log_contexts(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = line.trim_start();
    while let Some(inner) = rest.strip_prefix('[') {
        let Some((tag, after)) = inner.split_once(']') else {
            break;
        };
        if let Some((name, _)) = tag.split_once(" @ ") {
            found.push(name);
        }
        rest = after.trim_start();
    }
    found
}

fn context_name(context: &str) -> &str {
    let name = context.rsplit('/').next().unwrap_or(context);
    name.strip_prefix("enc:").unwrap_or(name)
}

fn names_encoder(context: &str, encoder: &str) -> bool {
    context_name(context) == encoder
}

fn every_context(stderr: &str) -> Vec<String> {
    let mut contexts: Vec<String> = Vec::new();
    let names = stderr
        .lines()
        .flat_map(log_contexts)
        .map(context_name)
        .filter(|name| name.len() <= CONTEXT_CHARS);
    for name in names {
        if contexts.len() == KEPT_CONTEXTS {
            break;
        }
        if !contexts.iter().any(|existing| existing == name) {
            contexts.push(name.to_owned());
        }
    }
    contexts
}

fn first_and_last_lines(stderr: &str) -> Vec<String> {
    let mut lines = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| line.chars().take(LINE_CHARS).collect::<String>());
    let Some(first) = lines.next() else {
        return Vec::new();
    };
    let rest: Vec<String> = lines.collect();
    let skip = rest.len().saturating_sub(KEPT_LINES - 1);
    std::iter::once(first)
        .chain(rest.into_iter().skip(skip))
        .collect()
}

pub(crate) fn from_ffmpeg(
    code: Option<i32>,
    stderr: &str,
    source: &Path,
    output: &Path,
) -> Failure {
    if source_gone(source) {
        return Failure::SourceGone {
            path: source.to_path_buf(),
        };
    }
    let lower = stderr.to_lowercase();
    let says = |words: &str| lower.lines().any(|line| line.contains(words));
    let about_output = |words: &str| {
        lower.lines().any(|line| {
            line.contains(words)
                && (line.contains("output")
                    || line.contains("out#")
                    || line.contains("muxer")
                    || line.contains("trailer"))
        })
    };
    let about_input = |words: &str| {
        lower
            .lines()
            .any(|line| line.contains(words) && (line.contains("input") || line.contains("in#")))
    };
    if says("no space left on device") || says("disk full") || says("there is not enough space") {
        return Failure::DiskFull {
            path: output.to_path_buf(),
        };
    }
    if about_output("permission denied") || about_output("read-only file system") {
        return Failure::NotWritable {
            path: output.to_path_buf(),
        };
    }
    if about_output("no such file or directory") {
        return Failure::FolderMissing {
            path: output.to_path_buf(),
        };
    }
    if about_input("permission denied") && in_use(source) {
        return Failure::InUse {
            path: source.to_path_buf(),
        };
    }
    let lines = first_and_last_lines(stderr);
    match code {
        Some(code) if is_crash(code) => Failure::FfmpegCrashed { code, lines },
        code => Failure::FfmpegFailed {
            code,
            lines,
            contexts: every_context(stderr),
        },
    }
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

fn folder(path: &Path) -> String {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| shown(path), shown)
}

impl fmt::Display for Failure {
    fn fmt(&self, fmt_out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Canceled => fmt_out.write_str(CANCELED),
            Failure::TooLong => fmt_out.write_str(TOO_LONG),
            Failure::DiskFull { path } => write!(
                fmt_out,
                "There isn't enough free space in {}. Free up some space or save somewhere else.",
                folder(path)
            ),
            Failure::NotWritable { path } => write!(
                fmt_out,
                "Backtrack isn't allowed to save in {}. Save somewhere else.",
                folder(path)
            ),
            Failure::FolderMissing { path } => write!(
                fmt_out,
                "The folder {} isn't there anymore. Save somewhere else.",
                folder(path)
            ),
            Failure::InUse { path } => write!(
                fmt_out,
                "{} is open in another app. Close it there and try again.",
                shown(path)
            ),
            Failure::SourceGone { path } => {
                write!(
                    fmt_out,
                    "The original video was moved or deleted: {}",
                    shown(path)
                )
            }
            Failure::FfmpegMissing { .. } => {
                fmt_out.write_str("ffmpeg is missing. Get it again in Settings, under Editor.")
            }
            Failure::FfmpegFailed { lines, .. } => {
                fmt_out.write_str(&failure("ffmpeg", &lines.join("\n")))
            }
            Failure::FfmpegCrashed { code, .. } => {
                write!(
                    fmt_out,
                    "ffmpeg crashed (error 0x{:08X}). Try again.",
                    (*code).cast_unsigned()
                )
            }
            Failure::Other { message } => fmt_out.write_str(message),
        }
    }
}

impl From<Failure> for String {
    fn from(fail: Failure) -> String {
        fail.to_string()
    }
}
