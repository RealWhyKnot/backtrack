use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bt_core::ipc::Command;
use bt_num::saturate;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, PROPERTYKEY, WIN32_ERROR};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
    REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW,
    RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, FOLDERID_UserProgramFiles, IShellLinkW, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED,
    SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR};

use crate::install::{Layout, Step, System, autostart_step};
use crate::instance::{Names, is_running};
use crate::pipe_client;
use crate::text;

const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};
const QUIT_WAIT: Duration = Duration::from_secs(10);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the path SHGetKnownFolderPath returns is read once and then freed exactly once with CoTaskMemFree.
    unsafe {
        let raw_path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path_str = raw_path.to_string().ok();
        CoTaskMemFree(Some(raw_path.0.cast_const().cast()));
        path_str.filter(|text| !text.is_empty()).map(PathBuf::from)
    }
}

pub fn layout(data_dir: &Path, clips_dir: &Path) -> Result<Layout, String> {
    let source_exe = std::env::current_exe()
        .map_err(|err| format!("Couldn't find Backtrack's own exe: {err}"))?;
    let programs = known_folder(&FOLDERID_UserProgramFiles)
        .or_else(|| bt_core::paths::local_app_data().map(|dir| dir.join("Programs")))
        .ok_or_else(|| {
            text::install_step_failed(
                "find the programs folder",
                "Windows didn't return its location",
            )
        })?;
    let start_menu_dir = known_folder(&FOLDERID_Programs).ok_or_else(|| {
        text::install_step_failed(
            "find the Start menu folder",
            "Windows didn't return its location",
        )
    })?;
    Ok(Layout {
        source_exe,
        install_dir: programs.join(bt_core::APP_NAME),
        start_menu_dir,
        data_dir: data_dir.to_path_buf(),
        clips_dir: clips_dir.to_path_buf(),
    })
}

pub fn layout_here(data_dir: &Path, clips_dir: &Path) -> Result<Layout, String> {
    let mut layout = layout(data_dir, clips_dir)?;
    if let Some(dir) = layout.source_exe.parent() {
        layout.install_dir = dir.to_path_buf();
    }
    Ok(layout)
}

#[must_use]
pub fn is_portable(exe: &Path) -> bool {
    exe.parent()
        .is_some_and(|dir| dir.join("backtrack.portable").is_file())
}

#[must_use]
pub fn is_set_up(exe: &Path) -> bool {
    exe.parent()
        .is_some_and(|dir| dir.join(bt_update::package::UNINSTALLER).is_file())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Autostart {
    Write,
    Remove,
    Keep,
}

fn run_target(value: &str) -> PathBuf {
    let value = value.trim();
    if let Some(rest) = value.strip_prefix('"') {
        return PathBuf::from(rest.split('"').next().unwrap_or(rest));
    }
    let end = value
        .to_ascii_lowercase()
        .find(".exe")
        .map_or(value.len(), |at| at + ".exe".len());
    PathBuf::from(&value[..end])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExeKind {
    Installed,
    Portable,
}

fn autostart_choice(
    enabled: bool,
    kind: ExeKind,
    current: Option<&str>,
    wanted: &str,
    here: impl Fn(&Path) -> bool,
    alive: impl Fn(&Path) -> bool,
) -> Autostart {
    let Some(current) = current else {
        return if enabled {
            Autostart::Write
        } else {
            Autostart::Keep
        };
    };
    let target = run_target(current);
    let ours = here(&target);
    let dead = !alive(&target);
    match enabled {
        true if ours && current.trim() == wanted => Autostart::Keep,
        true if ours || dead || kind == ExeKind::Installed => Autostart::Write,
        false if ours || dead => Autostart::Remove,
        _ => Autostart::Keep,
    }
}

pub fn apply_start_with_windows(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Couldn't find Backtrack's own exe: {err}"))?;
    let installed = known_folder(&FOLDERID_UserProgramFiles)
        .map(|dir| dir.join(bt_core::APP_NAME).join(crate::install::EXE_NAME))
        .is_some_and(|path| same_path(&path, &exe))
        || is_set_up(&exe);
    if !installed && !is_portable(&exe) {
        tracing::info!(
            "start with Windows left alone because {} isn't installed",
            exe.display()
        );
        return Ok(());
    }
    let key = crate::install::RUN_KEY;
    let current = reg_get(HKEY_CURRENT_USER, key, crate::install::RUN_VALUE);
    let kind = if installed {
        ExeKind::Installed
    } else {
        ExeKind::Portable
    };
    let choice = autostart_choice(
        enabled,
        kind,
        current.as_deref(),
        &crate::install::run_command(&exe),
        |target| same_path(target, &exe),
        Path::is_file,
    );
    match choice {
        Autostart::Keep => {
            if let Some(current) = &current
                && !same_path(&run_target(current), &exe)
            {
                tracing::info!("start with Windows left pointing at {current}");
            }
            Ok(())
        }
        Autostart::Write | Autostart::Remove => {
            if let Some(current) = &current {
                tracing::info!(
                    "start with Windows was {current}, now {choice:?} for {}",
                    exe.display()
                );
            }
            WinSystem::default().run(&autostart_step(choice == Autostart::Write, &exe))
        }
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left_canon), Ok(right_canon)) => left_canon == right_canon,
        _ => left.as_os_str().eq_ignore_ascii_case(right.as_os_str()),
    }
}

fn check(code: WIN32_ERROR) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(windows::core::Error::from(code.to_hresult()).message())
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key is owned by this guard and closed only here.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn open(root: HKEY, path: &str, access: REG_SAM_FLAGS) -> Result<Option<Key>, String> {
    let mut key = HKEY::default();
    // SAFETY: the path HSTRING and `key` out-pointer both live across the call.
    let code = unsafe { RegOpenKeyExW(root, &HSTRING::from(path), None, access, &raw mut key) };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check(code)?;
    Ok(Some(Key(key)))
}

pub fn reg_set(root: HKEY, path: &str, name: &str, value: &str) -> Result<(), String> {
    let mut key = HKEY::default();
    // SAFETY: the path HSTRING and `key` out-pointer both live across the call.
    check(unsafe {
        RegCreateKeyExW(
            root,
            &HSTRING::from(path),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &raw mut key,
            None,
        )
    })?;
    let key = Key(key);
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes: Vec<u8> = wide.iter().flat_map(|code| code.to_le_bytes()).collect();
    // SAFETY: `key` is an open key, and `name` and `bytes` outlive the call.
    check(unsafe { RegSetValueExW(key.0, &HSTRING::from(name), None, REG_SZ, Some(&bytes)) })
}

#[must_use]
pub fn reg_get(root: HKEY, path: &str, name: &str) -> Option<String> {
    let key = open(root, path, KEY_QUERY_VALUE).ok()??;
    let wide_name = HSTRING::from(name);
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    // SAFETY: `key` is an open key, and `kind` and `size` are writable locals.
    let code = unsafe {
        RegQueryValueExW(
            key.0,
            &wide_name,
            None,
            Some(&raw mut kind),
            None,
            Some(&raw mut size),
        )
    };
    if code != ERROR_SUCCESS || kind != REG_SZ {
        return None;
    }
    let mut buffer = vec![0u16; saturate::<usize, _>(size).div_ceil(2)];
    // SAFETY: `buffer` holds `size` bytes, which is the size the previous query reported.
    let code = unsafe {
        RegQueryValueExW(
            key.0,
            &wide_name,
            None,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut size),
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    buffer.truncate(saturate::<usize, _>(size) / 2);
    while buffer.last() == Some(&0) {
        buffer.pop();
    }
    Some(String::from_utf16_lossy(&buffer))
}

fn is_empty(key: &Key) -> bool {
    let mut subkeys = 0u32;
    let mut values = 0u32;
    // SAFETY: `key` is an open key, and every out-pointer is a writable local or None.
    let code = unsafe {
        RegQueryInfoKeyW(
            key.0,
            None,
            None,
            None,
            Some(&raw mut subkeys),
            None,
            None,
            Some(&raw mut values),
            None,
            None,
            None,
            None,
        )
    };
    code == ERROR_SUCCESS && subkeys == 0 && values == 0
}

pub fn reg_delete_value(root: HKEY, path: &str, name: &str) -> Result<(), String> {
    let Some(key) = open(root, path, KEY_SET_VALUE | KEY_QUERY_VALUE)? else {
        return Ok(());
    };
    // SAFETY: `key` is an open key, and the name HSTRING outlives the call.
    let code = unsafe { RegDeleteValueW(key.0, &HSTRING::from(name)) };
    if code != ERROR_FILE_NOT_FOUND {
        check(code)?;
    }
    let empty = is_empty(&key);
    drop(key);
    if empty && path.ends_with(r"\OpenWithProgids") {
        // SAFETY: `root` is a predefined key, and the path HSTRING outlives the call.
        unsafe {
            let _ = RegDeleteKeyW(root, &HSTRING::from(path));
        }
    }
    Ok(())
}

pub fn reg_delete_tree(root: HKEY, path: &str) -> Result<(), String> {
    // SAFETY: `root` is a predefined key, and the path HSTRING outlives the call.
    let code = unsafe { RegDeleteTreeW(root, &HSTRING::from(path)) };
    if code != ERROR_FILE_NOT_FOUND {
        check(code)?;
    }
    // SAFETY: `root` is a predefined key, and the path HSTRING outlives the call.
    let code = unsafe { RegDeleteKeyW(root, &HSTRING::from(path)) };
    if code == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        check(code)
    }
}

struct Com(bool);

impl Com {
    fn init() -> Com {
        // SAFETY: COM is initialised on this thread, and the matching CoUninitialize runs when the guard drops.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: this guard owns the CoInitializeEx call that succeeded on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn write_shortcut(path: &Path, target: &Path, app_id: &str) -> windows::core::Result<()> {
    let _com = Com::init();
    // SAFETY: COM is initialised on this thread, and every HSTRING outlives the call it is passed to.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        let store: IPropertyStore = link.cast()?;
        store.SetValue(&PKEY_APP_USER_MODEL_ID, &PROPVARIANT::from(app_id))?;
        store.Commit()?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(path.as_os_str()), true)?;
    }
    Ok(())
}

fn ignore_missing(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

pub fn every_name(data: &Path) -> Result<Vec<Names>, String> {
    let mut all = vec![Names::for_login()?];
    all.extend(Names::legacy(data));
    Ok(all)
}

pub fn quit(all: &[Names]) -> Result<(), String> {
    for names in all {
        stop_running(names)?;
    }
    Ok(())
}

fn stop_running(names: &Names) -> Result<(), String> {
    for (mutex, pipe) in [
        (&names.editor_mutex, &names.editor_pipe),
        (&names.recorder_mutex, &names.recorder_pipe),
    ] {
        if !is_running(mutex) {
            continue;
        }
        if let Err(err) = pipe_client::send(pipe, &Command::Quit, Duration::from_secs(2)) {
            tracing::warn!("couldn't ask {pipe} to quit: {err:?}");
        }
        let deadline = Instant::now() + QUIT_WAIT;
        while is_running(mutex) {
            if Instant::now() > deadline {
                return Err(text::still_running(QUIT_WAIT.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

fn command_shell() -> PathBuf {
    std::env::var_os("ComSpec").map_or_else(|| PathBuf::from("cmd.exe"), PathBuf::from)
}

const REMOVE_FILE_VAR: &str = "BACKTRACK_REMOVE_FILE";
const REMOVE_DIR_VAR: &str = "BACKTRACK_REMOVE_DIR";
const REMOVAL_WAIT: &str = "ping -n 3 127.0.0.1 >nul & ";
const REMOVAL_STEPS: &str =
    "del /f /q \"%BACKTRACK_REMOVE_FILE%\" & rmdir \"%BACKTRACK_REMOVE_DIR%\"";

fn removal_script(wait: &str) -> String {
    format!("/d /c \"{wait}{REMOVAL_STEPS}\"")
}

fn removal(path: &Path, wait: &str) -> std::process::Command {
    let dir = path.parent().unwrap_or(path);
    let mut command = std::process::Command::new(command_shell());
    command
        .raw_arg(removal_script(wait))
        .env(REMOVE_FILE_VAR, path)
        .env(REMOVE_DIR_VAR, dir)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

fn remove_exe_later(path: &Path) -> Result<(), String> {
    removal(path, REMOVAL_WAIT)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Couldn't start removing {}: {err}", path.display()))
}

fn remove_exe(path: &Path) -> Result<(), String> {
    let running = std::env::current_exe().is_ok_and(|exe| same_path(&exe, path));
    if running {
        return remove_exe_later(path);
    }
    ignore_missing(std::fs::remove_file(path))
        .map_err(|err| format!("Couldn't delete {}: {err}", path.display()))
}

#[derive(Default)]
pub struct WinSystem {
    running: Option<Vec<Names>>,
}

impl WinSystem {
    #[must_use]
    pub fn new(running: Vec<Names>) -> WinSystem {
        WinSystem {
            running: Some(running),
        }
    }

    fn step(&mut self, step: &Step) -> Result<(), (String, String)> {
        let registry = |res: Result<(), String>| {
            res.map_err(|err| ("change a setting in the registry".to_string(), err))
        };
        match step {
            Step::StopRunning => match &self.running {
                Some(names) => quit(names).map_err(|err| (String::new(), err)),
                None => Ok(()),
            },
            Step::CopyExe { from, to } => {
                let what = || format!("copy Backtrack to {}", to.display());
                if let Some(dir) = to.parent() {
                    std::fs::create_dir_all(dir).map_err(|err| (what(), err.to_string()))?;
                }
                std::fs::copy(from, to)
                    .map(|_| ())
                    .map_err(|err| (what(), err.to_string()))
            }
            Step::Shortcut {
                path,
                target,
                app_id,
            } => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                write_shortcut(path, target, app_id)
                    .map_err(|err| ("add Backtrack to the Start menu".to_string(), err.message()))
            }
            Step::SetValue { key, name, value } => {
                registry(reg_set(HKEY_CURRENT_USER, key, name, value))
            }
            Step::DeleteValue { key, name } => {
                registry(reg_delete_value(HKEY_CURRENT_USER, key, name))
            }
            Step::DeleteTree { key } => registry(reg_delete_tree(HKEY_CURRENT_USER, key)),
            Step::RemoveFile { path } => ignore_missing(std::fs::remove_file(path))
                .map_err(|err| (format!("delete {}", path.display()), err.to_string())),
            Step::RemoveExe { path } => {
                remove_exe(path).map_err(|err| (format!("delete {}", path.display()), err))
            }
            Step::RemoveEmptyDir { path } => {
                let _ = std::fs::remove_dir(path);
                Ok(())
            }
            Step::RemoveTree { path } => ignore_missing(std::fs::remove_dir_all(path))
                .map_err(|err| (format!("delete {}", path.display()), err.to_string())),
            Step::NotifyAssociations => {
                // SAFETY: SHCNE_ASSOCCHANGED takes no item pointers, so both are None.
                unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
                Ok(())
            }
            Step::Start { exe } => std::process::Command::new(exe)
                .current_dir(exe.parent().unwrap_or(exe))
                .spawn()
                .map(|_| ())
                .map_err(|err| (String::new(), err.to_string())),
        }
    }
}

impl System for WinSystem {
    fn run(&mut self, step: &Step) -> Result<(), String> {
        self.step(step).map_err(|(what, reason)| {
            if what.is_empty() {
                reason
            } else {
                text::install_step_failed(&what, &reason)
            }
        })
    }
}
