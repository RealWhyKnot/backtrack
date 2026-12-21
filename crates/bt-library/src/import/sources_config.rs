use std::path::{Path, PathBuf};

use super::sources::DiscoveryEnv;

pub(super) fn medal_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.medal_paths.clone();
    if let Some(local) = &env.local_app_data {
        let settings = local.join("Medal").join("store").join("settings.json");
        if let Ok(text) = std::fs::read_to_string(&settings)
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(&text)
        {
            for key in ["clipsFolder", "recFolder", "clipFolder"] {
                if let Some(folder) = val.get(key).and_then(|value| value.as_str())
                    && !folder.trim().is_empty()
                {
                    out.push(PathBuf::from(folder.trim()));
                }
            }
            if let Some(rec) = val.get("recorder") {
                for key in ["clipFolder", "clipsFolder", "recFolder"] {
                    if let Some(folder) = rec.get(key).and_then(|value| value.as_str())
                        && !folder.trim().is_empty()
                    {
                        out.push(PathBuf::from(folder.trim()));
                    }
                }
            }
        }
    }
    if env.include_c_medal_fallback {
        out.push(PathBuf::from(r"C:\Medal\Clips"));
    }
    if let Some(videos) = &env.videos_dir {
        out.push(videos.join("Medal"));
        out.push(videos.join("Medal").join("Clips"));
    }
    out
}

pub(super) fn shadowplay_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.shadowplay_paths.clone();
    if let Some(videos) = &env.videos_dir {
        out.push(videos.join("NVIDIA"));
    }
    out
}

pub(super) fn outplayed_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.outplayed_paths.clone();
    if let Some(videos) = &env.videos_dir {
        out.push(videos.join("Overwolf").join("Outplayed"));
        out.push(videos.join("Outplayed"));
    }
    if let Some(local) = &env.local_app_data {
        let settings_dir = local.join("Overwolf").join("Settings");
        if let Ok(entries) = std::fs::read_dir(&settings_dir) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|file_type| file_type.is_file()) {
                    continue;
                }
                let path = entry.path();
                let ext = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(str::to_ascii_lowercase);
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                match ext.as_deref() {
                    Some("xml") => {
                        for dir in extract_overwolf_xml(&text) {
                            push_overwolf_dir(&mut out, &dir);
                        }
                    }
                    Some("json") => {
                        for dir in extract_overwolf_json(&text) {
                            push_overwolf_dir(&mut out, &dir);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

fn push_overwolf_dir(out: &mut Vec<PathBuf>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let path = PathBuf::from(trimmed);
    let ends_outplayed = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("Outplayed"));
    if !ends_outplayed {
        out.push(path.join("Outplayed"));
    }
    out.push(path);
}

fn extract_overwolf_xml(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tag in [
        "CapturedVideosFolder",
        "VideoFolder",
        "OutplayedFolder",
        "ClipsFolder",
        "MediaFolder",
    ] {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        let lower = text.to_ascii_lowercase();
        let open_l = open.to_ascii_lowercase();
        let close_l = close.to_ascii_lowercase();
        let mut cursor = 0;
        while let Some(start) = lower[cursor..].find(&open_l) {
            let val_start = cursor + start + open.len();
            let Some(end) = lower[val_start..].find(&close_l) else {
                break;
            };
            let val = text[val_start..val_start + end].trim();
            if !val.is_empty() {
                out.push(val.to_string());
            }
            cursor = val_start + end + close.len();
        }
    }
    out
}

fn extract_overwolf_json(text: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_json_paths(&val, &mut out);
    out
}

fn collect_json_paths(val: &serde_json::Value, out: &mut Vec<String>) {
    let Some(map) = val.as_object() else {
        return;
    };
    for (key, value) in map {
        if let Some(raw) = value.as_str() {
            let key_lower = key.to_ascii_lowercase();
            if matches!(
                key_lower.as_str(),
                "capturedvideosfolder"
                    | "capturefolder"
                    | "clipsfolder"
                    | "clipfolder"
                    | "videofolder"
                    | "outplayedfolder"
                    | "mediafolder"
                    | "savepath"
                    | "recfolder"
            ) && !raw.trim().is_empty()
            {
                out.push(raw.trim().to_string());
            }
        } else if value.is_object() {
            collect_json_paths(value, out);
        }
    }
}

pub(super) fn steelseries_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.steelseries_paths.clone();
    if let Some(videos) = &env.videos_dir {
        out.push(videos.join("SteelSeries"));
        out.push(videos.join("Moments"));
    }
    out
}

pub(super) fn obs_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.obs_paths.clone();
    if let Some(app_data) = &env.app_data {
        let profiles = app_data.join("obs-studio").join("basic").join("profiles");
        if let Ok(entries) = std::fs::read_dir(&profiles) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
                    continue;
                }
                let ini = entry.path().join("basic.ini");
                if let Ok(text) = std::fs::read_to_string(&ini) {
                    out.extend(parse_obs_ini(&text));
                }
            }
        }
    }
    out
}

fn parse_obs_ini(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut in_section = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = &line[1..line.len() - 1];
            in_section =
                sec.eq_ignore_ascii_case("SimpleOutput") || sec.eq_ignore_ascii_case("AdvOut");
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("FilePath")
            || key.eq_ignore_ascii_case("RecFilePath")
            || key.eq_ignore_ascii_case("FFFilePath")
        {
            let value = value.trim().trim_matches('"').trim();
            if !value.is_empty() {
                out.push(PathBuf::from(value));
            }
        }
    }
    out
}

pub(super) fn amd_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.amd_paths.clone();
    if let Some(videos) = &env.videos_dir {
        out.push(videos.join("Radeon ReLive"));
    }
    out
}

pub(super) fn xbox_candidates(env: &DiscoveryEnv) -> Vec<PathBuf> {
    let mut out = env.xbox_paths.clone();
    if let Some(profile) = &env.user_profile {
        out.push(profile.join("Videos").join("Captures"));
    }
    if let Some(videos) = &env.videos_dir {
        out.push(videos.join("Captures"));
    }
    out
}

pub(super) fn expand_path(path: &Path, env: &DiscoveryEnv) -> PathBuf {
    let text = path.to_string_lossy();
    if !text.contains('%') {
        return path.to_path_buf();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_ref();
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let var = &after[..end];
        if let Some(val) = resolve_env_var(var, env) {
            out.push_str(&val);
        } else {
            out.push('%');
            out.push_str(var);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    PathBuf::from(out)
}

fn resolve_env_var(name: &str, env: &DiscoveryEnv) -> Option<String> {
    if name.eq_ignore_ascii_case("USERPROFILE")
        && let Some(path) = &env.user_profile
    {
        return Some(path.to_string_lossy().into_owned());
    }
    if name.eq_ignore_ascii_case("LOCALAPPDATA")
        && let Some(path) = &env.local_app_data
    {
        return Some(path.to_string_lossy().into_owned());
    }
    if name.eq_ignore_ascii_case("APPDATA")
        && let Some(path) = &env.app_data
    {
        return Some(path.to_string_lossy().into_owned());
    }
    std::env::var_os(name).map(|val| val.to_string_lossy().into_owned())
}

#[cfg(windows)]
pub(super) fn system_roaming_app_data() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::FOLDERID_RoamingAppData;
    bt_core::win::known_folder(&FOLDERID_RoamingAppData)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
}

#[cfg(not(windows))]
pub(super) fn system_roaming_app_data() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(windows)]
pub(super) mod win_reg {
    use core::ffi::c_void;

    use bt_core::win::{until_nul, wide};
    use bt_num::saturate;

    type Hkey = *mut c_void;
    const KEY_READ: u32 = 0x0002_0019;
    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    const REG_BINARY: u32 = 3;
    const MAX_BYTES: usize = 32 * 1024;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegOpenKeyExW(
            hkey: Hkey,
            subkey: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut Hkey,
        ) -> u32;
        fn RegQueryValueExW(
            hkey: Hkey,
            value_name: *const u16,
            reserved: *mut u32,
            val_type: *mut u32,
            data: *mut u8,
            cb_data: *mut u32,
        ) -> u32;
        fn RegCloseKey(hkey: Hkey) -> u32;
    }

    struct RegKey(Hkey);

    impl Drop for RegKey {
        fn drop(&mut self) {
            // SAFETY: `self.0` was opened by RegOpenKeyExW and is closed once here.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    pub(in crate::import) fn read_hkcu_string(subkey: &str, name: &str) -> Option<String> {
        let hkcu: Hkey = std::ptr::without_provenance_mut((-2_147_483_647_isize).cast_unsigned());
        let subkey = wide(subkey);
        let mut handle = core::ptr::null_mut();
        // SAFETY: `subkey` is NUL-terminated UTF-16 and `handle` is a writable local pointer.
        let status = unsafe { RegOpenKeyExW(hkcu, subkey.as_ptr(), 0, KEY_READ, &raw mut handle) };
        if status != ERROR_SUCCESS || handle.is_null() {
            return None;
        }
        let key = RegKey(handle);
        let name = wide(name);
        let mut buf: Vec<u8> = vec![0; 1024];
        loop {
            let mut val_type = 0u32;
            let mut bytes = saturate::<u32, _>(buf.len());
            // SAFETY: `key.0` is open, `name` is NUL-terminated UTF-16, and `buf` holds `bytes` bytes.
            let status = unsafe {
                RegQueryValueExW(
                    key.0,
                    name.as_ptr(),
                    core::ptr::null_mut(),
                    &raw mut val_type,
                    buf.as_mut_ptr(),
                    &raw mut bytes,
                )
            };
            if status == ERROR_MORE_DATA && buf.len() < MAX_BYTES {
                let next = saturate::<usize, _>(bytes)
                    .max(buf.len() * 2)
                    .min(MAX_BYTES);
                buf.resize(next, 0);
                continue;
            }
            if status != ERROR_SUCCESS {
                return None;
            }
            if !matches!(val_type, REG_SZ | REG_EXPAND_SZ | REG_BINARY) {
                return None;
            }
            let used = saturate::<usize, _>(bytes).min(buf.len());
            let units: Vec<u16> = buf[..used]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let text = String::from_utf16_lossy(until_nul(&units))
                .trim()
                .to_string();
            return (!text.is_empty()).then_some(text);
        }
    }
}
