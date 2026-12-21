use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bt_core::win::OwnedHandle;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError,
};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW,
};
use windows::Win32::System::Threading::{CreateMutexExW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::core::HSTRING;

const LOCK_RETRY: Duration = Duration::from_millis(300);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Names {
    pub recorder_mutex: String,
    pub editor_mutex: String,
    pub recorder_pipe: String,
    pub editor_pipe: String,
}

impl Names {
    pub fn for_login() -> Result<Names, String> {
        let sid = crate::pipe::current_user_sid()?;
        let session = crate::pipe::current_session_id()?;
        Ok(Names::login(&sid, session))
    }

    #[must_use]
    pub fn login(sid: &str, session: u32) -> Names {
        let tag = format!("{}-{sid}-{session}", bt_core::APP_ID);
        Names::from_pipe(&format!(r"\\.\pipe\{tag}"))
    }

    #[must_use]
    pub fn from_pipe(recorder_pipe: &str) -> Names {
        let tag = recorder_pipe.rsplit('\\').next().unwrap_or(recorder_pipe);
        Names {
            recorder_mutex: format!(r"Local\{tag}-recorder"),
            editor_mutex: format!(r"Local\{tag}-editor"),
            recorder_pipe: recorder_pipe.to_string(),
            editor_pipe: format!("{recorder_pipe}-editor"),
        }
    }

    #[must_use]
    pub fn legacy(data: &Path) -> Vec<Names> {
        let user = std::env::var("USERNAME").unwrap_or_default();
        let current = std::env::var("SESSIONNAME").unwrap_or_default();
        let tag = bt_core::ipc::data_tag(data);
        let listed = list_pipes();
        let mut names = Vec::new();
        for session in [current.as_str(), "", "Console"] {
            let head = bt_core::ipc::legacy_pipe_head(&user, session);
            let others = tagged_pipes(&head, &listed);
            for pipe in [format!("{head}-{tag}"), head].into_iter().chain(others) {
                let entry = Names::from_pipe(&pipe);
                if !names.contains(&entry) {
                    names.push(entry);
                }
            }
        }
        names
    }
}

const PIPE_ROOT: &str = r"\\.\pipe\";

fn tagged_pipes(head: &str, listed: &[String]) -> Vec<String> {
    let Some(short) = head.strip_prefix(PIPE_ROOT) else {
        return Vec::new();
    };
    listed
        .iter()
        .filter(|name| {
            let tag = name
                .get(..short.len())
                .filter(|start| start.eq_ignore_ascii_case(short))
                .and_then(|_| name[short.len()..].strip_prefix('-'));
            tag.is_some_and(|tag| {
                tag.len() == 12 && tag.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        })
        .map(|name| format!("{PIPE_ROOT}{name}"))
        .collect()
}

fn list_pipes() -> Vec<String> {
    let mut found = Vec::new();
    let mut entry = WIN32_FIND_DATAW::default();
    let Ok(search) =
        // SAFETY: the pattern HSTRING and `entry` both live across the call.
        (unsafe { FindFirstFileW(&HSTRING::from(format!("{PIPE_ROOT}*")), &raw mut entry) })
    else {
        return found;
    };
    loop {
        let name = &entry.cFileName;
        let len = name.iter().position(|&ch| ch == 0).unwrap_or(name.len());
        found.push(String::from_utf16_lossy(&name[..len]));
        // SAFETY: `search` is the open handle from FindFirstFileW, and `entry` is writable.
        if unsafe { FindNextFileW(search, &raw mut entry) }.is_err() {
            break;
        }
    }
    // SAFETY: `search` is the open handle from FindFirstFileW and is closed only here.
    unsafe {
        let _ = FindClose(search);
    }
    found
}

pub struct Instance {
    _lock: File,
    _handle: OwnedHandle,
}

pub enum Claim {
    First(Instance),
    Taken,
}

pub fn claim(name: &str) -> Result<Claim, String> {
    let dir = bt_core::paths::local_app_data()
        .map(|base| base.join(bt_core::APP_NAME).join("locks"))
        .ok_or_else(|| crate::text::NO_LOCK_FOLDER.to_string())?;
    claim_in(&dir, name)
}

fn claim_in(dir: &Path, name: &str) -> Result<Claim, String> {
    let wide = HSTRING::from(name);
    // SAFETY: `wide` is a NUL-terminated name that outlives the call.
    let handle = match unsafe { CreateMutexExW(None, &wide, 0, SYNCHRONIZATION_SYNCHRONIZE.0) } {
        Ok(handle) => OwnedHandle::new(handle),
        Err(err) if err.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            tracing::warn!("{name} exists but can't be opened, so another copy is running");
            return Ok(Claim::Taken);
        }
        Err(err) => return Err(err.message()),
    };
    // SAFETY: GetLastError only reads this thread's last error value.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return Ok(Claim::Taken);
    }
    if let Some(lock) = lock_file(dir, name)? {
        Ok(Claim::First(Instance {
            _lock: lock,
            _handle: handle,
        }))
    } else {
        tracing::warn!("{name} was free but its lock file is held, so another copy is running");
        Ok(Claim::Taken)
    }
}

fn lock_path(dir: &Path, name: &str) -> PathBuf {
    let base = name.rsplit('\\').next().unwrap_or(name);
    dir.join(format!("{base}.lock"))
}

fn lock_file(dir: &Path, name: &str) -> Result<Option<File>, String> {
    let path = lock_path(dir, name);
    std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    let deadline = Instant::now() + LOCK_RETRY;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(file)),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(err)) => return Err(format!("{}: {err}", path.display())),
        }
    }
}

#[must_use]
pub fn is_running(name: &str) -> bool {
    let wide = HSTRING::from(name);
    // SAFETY: `wide` is a NUL-terminated name that outlives the call.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &wide) } {
        Ok(handle) => {
            drop(OwnedHandle::new(handle));
            true
        }
        Err(err) => err.code() != ERROR_FILE_NOT_FOUND.to_hresult(),
    }
}
