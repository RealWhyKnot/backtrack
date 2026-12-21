use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Ffmpeg;
use crate::proc::{command, output};

const VERSION_TIMEOUT: Duration = Duration::from_secs(15);
const PACKAGE_DEPTH: usize = 4;

pub(crate) fn exe_name(tool: &str) -> String {
    format!("{tool}{}", std::env::consts::EXE_SUFFIX)
}

pub(crate) fn locate(configured: &str, app_ffmpeg_dir: &Path) -> Option<Ffmpeg> {
    candidates(
        configured,
        app_ffmpeg_dir,
        std::env::var_os("PATH"),
        bt_core::paths::local_app_data(),
    )
    .iter()
    .find_map(|exe| from_exe(exe))
}

pub(crate) fn candidates(
    configured: &str,
    app_ffmpeg_dir: &Path,
    path_var: Option<OsString>,
    local_app_data: Option<PathBuf>,
) -> Vec<PathBuf> {
    let ffmpeg = exe_name("ffmpeg");
    let mut out = Vec::new();
    let configured = configured.trim().trim_matches('"');
    if !configured.is_empty() {
        let path = PathBuf::from(configured);
        if path.is_dir() {
            out.push(path.join(&ffmpeg));
            out.push(path.join("bin").join(&ffmpeg));
        } else {
            out.push(path);
        }
    }
    out.push(app_ffmpeg_dir.join(&ffmpeg));
    if let Some(var) = path_var {
        out.extend(
            std::env::split_paths(&var)
                .filter(|dir| !dir.as_os_str().is_empty())
                .map(|dir| dir.join(&ffmpeg)),
        );
    }
    if let Some(local) = local_app_data {
        let winget = local.join("Microsoft").join("WinGet");
        out.push(winget.join("Links").join(&ffmpeg));
        out.extend(winget_packages(&winget.join("Packages"), &ffmpeg));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|path| seen.insert(path.to_string_lossy().to_lowercase()) && path.is_file());
    out
}

fn winget_packages(packages: &Path, ffmpeg: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(packages) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .contains("ffmpeg")
        })
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    let mut out = Vec::new();
    for dir in dirs {
        let mut found = Vec::new();
        find_bin(&dir, ffmpeg, 0, &mut found);
        found.sort();
        found.reverse();
        out.extend(found);
    }
    out
}

fn find_bin(dir: &Path, ffmpeg: &str, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = entry.path();
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case("bin")
        {
            let exe = path.join(ffmpeg);
            if exe.is_file() {
                out.push(exe);
            }
        } else if depth < PACKAGE_DEPTH {
            find_bin(&path, ffmpeg, depth + 1, out);
        }
    }
}

pub(crate) fn from_exe(ffmpeg: &Path) -> Option<Ffmpeg> {
    if !ffmpeg.is_file() {
        return None;
    }
    let ffprobe = ffmpeg.with_file_name(exe_name("ffprobe"));
    if !ffprobe.is_file() {
        return None;
    }
    let text = output(command(ffmpeg).arg("-version"), Some(VERSION_TIMEOUT)).ok()?;
    let version = parse_version(&String::from_utf8_lossy(&text))?;
    Some(Ffmpeg {
        exe: ffmpeg.to_path_buf(),
        ffprobe,
        version,
    })
}

pub(crate) fn parse_version(text: &str) -> Option<String> {
    let first = text.lines().next()?.trim();
    let rest = first.strip_prefix("ffmpeg version ")?;
    let version = rest.split_whitespace().next()?;
    Some(version.to_string())
}
