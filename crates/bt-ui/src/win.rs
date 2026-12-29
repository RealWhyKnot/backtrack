use std::path::{Component, Path, PathBuf, Prefix};

use bt_num::saturate;

use crate::backend::{PickKind, PickRequest};

#[cfg(windows)]
pub(crate) fn random_bytes(out: &mut [u8]) -> Result<(), String> {
    use windows::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    // SAFETY: `out` is a writable slice and BCRYPT_USE_SYSTEM_PREFERRED_RNG needs no algorithm handle.
    unsafe { BCryptGenRandom(None, out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .map_err(|err| format!("Windows gave no random bytes: {err}"))
}

#[cfg(not(windows))]
pub fn random_bytes(out: &mut [u8]) -> Result<(), String> {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(out))
        .map_err(|e| format!("Couldn't read /dev/urandom: {e}"))
}

pub(crate) const SUPPORT_URL: &str = "https://whyknot.dev/supporters";

#[cfg(windows)]
pub(crate) fn open_support() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    let verb: Vec<u16> = OsStr::new("open").encode_wide().chain([0]).collect();
    let target: Vec<u16> = OsStr::new(SUPPORT_URL).encode_wide().chain([0]).collect();
    // SAFETY: `verb` and `target` are NUL-terminated UTF-16 strings kept alive for the call.
    let handle = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if handle.0.addr() <= 32 {
        return Err("Couldn't open your browser.".into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn open_support() -> Result<(), String> {
    Err("Opening links isn't supported on this system.".into())
}

pub(crate) fn reveal(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("That file isn't there anymore.".into());
    }
    let mut command = std::process::Command::new("explorer.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(format!("/select,\"{}\"", path.display()));
    }
    #[cfg(not(windows))]
    command.arg(path);
    command
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Couldn't open Explorer: {err}"))
}

#[cfg(windows)]
pub(crate) fn font_families() -> Vec<String> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::Graphics::Gdi::{
        DEFAULT_CHARSET, EnumFontFamiliesExW, GetDC, LOGFONTW, ReleaseDC, TEXTMETRICW,
    };

    unsafe extern "system" fn collect(
        font: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        out: LPARAM,
    ) -> i32 {
        // SAFETY: `out` carries the Vec pointer passed to EnumFontFamiliesExW, and `font` is valid for this callback.
        unsafe {
            let names =
                &mut *std::ptr::with_exposed_provenance_mut::<Vec<String>>(out.0.cast_unsigned());
            let face = &(*font).lfFaceName;
            let len = face.iter().position(|&ch| ch == 0).unwrap_or(face.len());
            names.push(String::from_utf16_lossy(&face[..len]));
        }
        1
    }

    let mut names: Vec<String> = Vec::new();
    // SAFETY: `names` outlives EnumFontFamiliesExW, and the screen DC is released once.
    unsafe {
        let dc = GetDC(None);
        let filter = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        EnumFontFamiliesExW(
            dc,
            &raw const filter,
            Some(collect),
            LPARAM(
                std::ptr::from_mut(&mut names)
                    .expose_provenance()
                    .cast_signed(),
            ),
            0,
        );
        ReleaseDC(None, dc);
    }
    tidy_fonts(names)
}

#[cfg(not(windows))]
pub fn font_families() -> Vec<String> {
    Vec::new()
}

#[cfg(windows)]
pub(crate) fn primary_screen() -> Option<(u32, u32)> {
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};

    let mut mode = DEVMODEW {
        dmSize: saturate::<u16, _>(std::mem::size_of::<DEVMODEW>()),
        ..Default::default()
    };
    // SAFETY: `mode` is a writable DEVMODEW with dmSize set.
    let found =
        unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &raw mut mode) }.as_bool();
    (found && mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0)
        .then_some((mode.dmPelsWidth, mode.dmPelsHeight))
}

#[cfg(not(windows))]
pub fn primary_screen() -> Option<(u32, u32)> {
    None
}

#[cfg(windows)]
pub(crate) fn memory() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: saturate::<u32, _>(std::mem::size_of::<MEMORYSTATUSEX>()),
        ..Default::default()
    };
    // SAFETY: `status` is a writable MEMORYSTATUSEX with dwLength set.
    match unsafe { GlobalMemoryStatusEx(&raw mut status) } {
        Ok(()) => status.ullTotalPhys,
        Err(_) => 0,
    }
}

#[cfg(not(windows))]
pub(crate) fn memory() -> u64 {
    0
}

pub(crate) fn tidy_fonts(names: Vec<String>) -> Vec<String> {
    let mut names: Vec<String> = names
        .into_iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty() && !name.starts_with('@'))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    names
}

pub(crate) const VIDEO_EXTENSIONS: [&str; 10] = [
    "mp4", "mkv", "mov", "webm", "m4v", "avi", "flv", "ts", "wmv", "mpg",
];

fn is_plain_path(path: &Path) -> bool {
    path.components().all(|part| match part {
        Component::Prefix(prefix) => matches!(
            prefix.kind(),
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(..) | Prefix::VerbatimUNC(..)
        ),
        Component::Normal(name) => !name.to_string_lossy().contains(':'),
        _ => true,
    })
}

pub(crate) fn is_video_path(path: &Path) -> bool {
    is_plain_path(path)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                VIDEO_EXTENSIONS
                    .iter()
                    .any(|vid| vid.eq_ignore_ascii_case(ext))
            })
}

pub(crate) fn video_filter_spec() -> String {
    VIDEO_EXTENSIONS
        .iter()
        .map(|ext| format!("*.{ext}"))
        .collect::<Vec<_>>()
        .join(";")
}

#[cfg(windows)]
fn set_file_types(
    dialog: &windows::Win32::UI::Shell::IFileDialog,
    request: &PickRequest,
) -> windows::core::Result<()> {
    use bt_editor::OutFormat;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::core::{HSTRING, PCWSTR, w};

    // SAFETY: every filter spec and its strings outlive the SetFileTypes and SetDefaultExtension calls.
    unsafe {
        let video_spec = HSTRING::from(video_filter_spec());
        let videos = [
            COMDLG_FILTERSPEC {
                pszName: w!("Videos"),
                pszSpec: PCWSTR(video_spec.as_ptr()),
            },
            COMDLG_FILTERSPEC {
                pszName: w!("All files"),
                pszSpec: w!("*.*"),
            },
        ];
        let save_names: Vec<(HSTRING, HSTRING)> = OutFormat::ALL
            .iter()
            .map(|format| {
                let spec: Vec<String> = format
                    .extensions()
                    .iter()
                    .map(|ext| format!("*.{ext}"))
                    .collect();
                (
                    HSTRING::from(format.kind_name()),
                    HSTRING::from(spec.join(";")),
                )
            })
            .collect();
        let saves: Vec<COMDLG_FILTERSPEC> = save_names
            .iter()
            .map(|(name, spec)| COMDLG_FILTERSPEC {
                pszName: PCWSTR(name.as_ptr()),
                pszSpec: PCWSTR(spec.as_ptr()),
            })
            .collect();
        let chosen = request
            .start
            .as_deref()
            .and_then(OutFormat::of_path)
            .unwrap_or_default();
        let chosen_at = OutFormat::ALL
            .iter()
            .position(|format| *format == chosen)
            .unwrap_or_default();
        let chosen_ext = HSTRING::from(chosen.extension());
        let srt = [COMDLG_FILTERSPEC {
            pszName: w!("Subtitles"),
            pszSpec: w!("*.srt"),
        }];
        let programs = [COMDLG_FILTERSPEC {
            pszName: w!("Programs"),
            pszSpec: w!("*.exe"),
        }];
        match request.kind {
            PickKind::Video | PickKind::Videos => dialog.SetFileTypes(&videos)?,
            PickKind::SaveVideo => {
                dialog.SetFileTypes(&saves)?;
                dialog.SetFileTypeIndex(saturate::<u32, _>(chosen_at + 1))?;
                dialog.SetDefaultExtension(&chosen_ext)?;
            }
            PickKind::SaveSubtitles => {
                dialog.SetFileTypes(&srt)?;
                dialog.SetDefaultExtension(w!("srt"))?;
            }
            PickKind::Program => dialog.SetFileTypes(&programs)?,
            PickKind::Folder => {}
        }
    }
    Ok(())
}

#[cfg(windows)]
fn set_start(
    dialog: &windows::Win32::UI::Shell::IFileDialog,
    request: &PickRequest,
    is_save: bool,
) -> windows::core::Result<()> {
    use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
    use windows::core::HSTRING;

    // SAFETY: the folder and file name strings outlive the calls that read them.
    unsafe {
        if let Some(start) = &request.start {
            let (folder, name) = if is_save || start.is_file() {
                (
                    start.parent().map(Path::to_path_buf),
                    start.file_name().map(std::borrow::ToOwned::to_owned),
                )
            } else {
                (Some(start.clone()), None)
            };
            if let Some(folder) = folder.filter(|dir| dir.is_dir()) {
                let item: windows::core::Result<IShellItem> =
                    SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None);
                if let Ok(item) = item {
                    dialog.SetFolder(&item)?;
                }
            }
            if let Some(name) = name.filter(|_| is_save) {
                dialog.SetFileName(&HSTRING::from(name.as_os_str()))?;
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn pick(request: &PickRequest) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };

    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
        FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
        IFileOpenDialog, IFileSaveDialog, IShellItem, SIGDN_FILESYSPATH,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::core::Interface;

    // SAFETY: COM is uninitialised once on this thread only after CoInitializeEx succeeded, and the dialog never outlives the block.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let result = (|| -> windows::core::Result<Vec<PathBuf>> {
            let is_save = matches!(request.kind, PickKind::SaveVideo | PickKind::SaveSubtitles);
            let dialog: IFileDialog = match request.kind {
                PickKind::SaveVideo | PickKind::SaveSubtitles => {
                    CoCreateInstance::<_, IFileSaveDialog>(
                        &FileSaveDialog,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )?
                    .cast()?
                }
                _ => CoCreateInstance::<_, IFileOpenDialog>(
                    &FileOpenDialog,
                    None,
                    CLSCTX_INPROC_SERVER,
                )?
                .cast()?,
            };
            let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            match request.kind {
                PickKind::Folder => options |= FOS_PICKFOLDERS,
                PickKind::SaveVideo | PickKind::SaveSubtitles => options |= FOS_OVERWRITEPROMPT,
                PickKind::Video | PickKind::Program => options |= FOS_FILEMUSTEXIST,
                PickKind::Videos => options |= FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT,
            }
            dialog.SetOptions(options)?;
            set_file_types(&dialog, request)?;
            set_start(&dialog, request, is_save)?;
            let owner = GetForegroundWindow();
            if dialog.Show(Some(owner)).is_err() {
                return Ok(Vec::new());
            }
            let path_of = |item: &IShellItem| -> windows::core::Result<Option<PathBuf>> {
                let raw = item.GetDisplayName(SIGDN_FILESYSPATH)?;
                let text = raw.to_string().ok();
                CoTaskMemFree(Some(raw.0.cast_const().cast()));
                Ok(text.map(PathBuf::from))
            };
            if request.kind == PickKind::Videos {
                let items = dialog.cast::<IFileOpenDialog>()?.GetResults()?;
                let mut paths = Vec::new();
                for idx in 0..items.GetCount()? {
                    paths.extend(path_of(&items.GetItemAt(idx)?)?);
                }
                return Ok(paths);
            }
            Ok(path_of(&dialog.GetResult()?)?.into_iter().collect())
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result.unwrap_or_else(|err| {
            tracing::warn!("file dialog failed: {err}");
            Vec::new()
        })
    }
}

#[cfg(not(windows))]
pub fn pick(_: &PickRequest) -> Vec<PathBuf> {
    Vec::new()
}
