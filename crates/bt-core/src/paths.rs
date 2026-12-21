use std::path::{Path, PathBuf};

use crate::APP_NAME;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub data: PathBuf,
}

impl AppPaths {
    pub fn resolve(override_dir: Option<&Path>) -> AppPaths {
        if let Some(dir) = override_dir {
            return AppPaths {
                data: dir.to_path_buf(),
            };
        }
        if let Some(dir) = portable_dir() {
            return AppPaths { data: dir };
        }
        let base = local_app_data().unwrap_or_else(std::env::temp_dir);
        AppPaths {
            data: base.join(APP_NAME),
        }
    }

    #[must_use]
    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }
    #[must_use]
    pub fn library_db(&self) -> PathBuf {
        self.data.join("library.db")
    }
    #[must_use]
    pub fn log(&self) -> PathBuf {
        self.data.join("backtrack.log")
    }
    #[must_use]
    pub fn buffer(&self) -> PathBuf {
        self.data.join("buffer")
    }
    #[must_use]
    pub fn ffmpeg_dir(&self) -> PathBuf {
        self.data.join("ffmpeg")
    }
    #[must_use]
    pub fn voice_dir(&self) -> PathBuf {
        self.data.join("voice")
    }
    #[must_use]
    pub fn whisper_dir(&self) -> PathBuf {
        self.data.join("whisper")
    }
    #[must_use]
    pub fn webview(&self) -> PathBuf {
        self.data.join("webview")
    }
    #[must_use]
    pub fn games_cache(&self) -> PathBuf {
        self.data.join("games")
    }
    #[must_use]
    pub fn proxies(&self) -> PathBuf {
        self.data.join("proxies")
    }
    #[must_use]
    pub fn exports_tmp(&self) -> PathBuf {
        self.data.join("export-tmp")
    }
    #[must_use]
    pub fn updates(&self) -> PathBuf {
        self.data.join("updates")
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.data)
    }
}

fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("backtrack.portable")
        .is_file()
        .then(|| dir.join("data"))
}

pub fn videos_dir() -> PathBuf {
    known_folder(Known::Videos)
        .or_else(|| std::env::var_os("USERPROFILE").map(|dir| PathBuf::from(dir).join("Videos")))
        .unwrap_or_else(std::env::temp_dir)
}

#[must_use]
pub fn default_clips_dir() -> PathBuf {
    videos_dir().join(APP_NAME)
}

#[must_use]
pub fn local_app_data() -> Option<PathBuf> {
    known_folder(Known::LocalAppData)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
}

#[derive(Clone, Copy)]
enum Known {
    Videos,
    LocalAppData,
}

#[cfg(windows)]
fn known_folder(which: Known) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Videos};
    crate::win::known_folder(match which {
        Known::Videos => &FOLDERID_Videos,
        Known::LocalAppData => &FOLDERID_LocalAppData,
    })
}

#[cfg(not(windows))]
fn known_folder(_: Known) -> Option<PathBuf> {
    None
}

const NAME_MAX: usize = 80;

const RESERVED: [&str; 32] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM0",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT0",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

fn fit_name(text: &str) -> String {
    let cut: String = text.chars().take(NAME_MAX).collect();
    cut.trim_end_matches(['.', ' ']).to_string()
}

fn is_reserved(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    RESERVED.contains(&stem.as_str())
}

#[must_use]
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            ctrl if ctrl.is_control() => ' ',
            valid => valid,
        })
        .collect();
    let out = fit_name(&cleaned.split_whitespace().collect::<Vec<_>>().join(" "));
    if out.is_empty() {
        return "Untitled".into();
    }
    if is_reserved(&out) {
        fit_name(&format!("_{out}"))
    } else {
        out
    }
}
