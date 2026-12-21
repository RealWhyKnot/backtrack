use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::convert::needs_conversion;
use super::layout::{self, Layout, detect, is_steam_manifest, steam_clip_dir};
#[cfg(windows)]
use super::sources_config::win_reg;
use super::sources_config::{
    amd_candidates, expand_path, medal_candidates, obs_candidates, outplayed_candidates,
    shadowplay_candidates, steelseries_candidates, system_roaming_app_data, xbox_candidates,
};
use super::{MAX_DEPTH, inside};
use crate::files::{absolute, is_hidden, is_video_file, path_key, same_path};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedSource {
    pub id: String,
    pub name: String,
    pub paths: Vec<PathBuf>,
    pub clip_count: u64,
    pub total_bytes: u64,
    pub needs_conversion: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoveryEnv {
    pub user_profile: Option<PathBuf>,
    pub videos_dir: Option<PathBuf>,
    pub local_app_data: Option<PathBuf>,
    pub app_data: Option<PathBuf>,
    pub medal_paths: Vec<PathBuf>,
    pub shadowplay_paths: Vec<PathBuf>,
    pub steam_roots: Vec<PathBuf>,
    pub outplayed_paths: Vec<PathBuf>,
    pub steelseries_paths: Vec<PathBuf>,
    pub obs_paths: Vec<PathBuf>,
    pub amd_paths: Vec<PathBuf>,
    pub xbox_paths: Vec<PathBuf>,
    pub include_c_medal_fallback: bool,
}

impl DiscoveryEnv {
    #[must_use]
    pub fn from_system() -> DiscoveryEnv {
        let mut env = DiscoveryEnv {
            user_profile: std::env::var_os("USERPROFILE").map(PathBuf::from),
            videos_dir: Some(bt_core::paths::videos_dir()),
            local_app_data: bt_core::paths::local_app_data(),
            app_data: system_roaming_app_data(),
            include_c_medal_fallback: cfg!(windows),
            ..DiscoveryEnv::default()
        };
        #[cfg(windows)]
        {
            if let Some(reg_path) = win_reg::read_hkcu_string(
                r"Software\NVIDIA Corporation\Global\ShadowPlay\NVSPCAPS",
                "DefaultPathW",
            ) {
                env.shadowplay_paths.push(PathBuf::from(reg_path));
            }
            if let Some(reg_path) = win_reg::read_hkcu_string(r"Software\Valve\Steam", "SteamPath")
            {
                env.steam_roots
                    .push(PathBuf::from(reg_path.replace('/', "\\")));
            }
            for name in ["MediaSaveLocation", "CapturePath"] {
                if let Some(reg_path) = win_reg::read_hkcu_string(r"Software\AMD\DVR", name) {
                    env.amd_paths.push(PathBuf::from(reg_path));
                }
            }
            if let Some(reg_path) = win_reg::read_hkcu_string(
                r"Software\Microsoft\Windows\CurrentVersion\Explorer\User Shell Folders",
                "{EDC0FE71-98D8-4F4A-B920-C8DC133CB165}",
            ) {
                env.xbox_paths.push(PathBuf::from(reg_path));
            }
        }
        env
    }
}

#[must_use]
pub fn discover_sources(clips_dir: &Path) -> Vec<DetectedSource> {
    discover_sources_in(clips_dir, &DiscoveryEnv::from_system())
}

#[must_use]
pub fn discover_sources_in(clips_dir: &Path, env: &DiscoveryEnv) -> Vec<DetectedSource> {
    let clips_abs = absolute(clips_dir);
    let clips_key = path_key(&clips_abs);
    let ctx = ScanCtx {
        clips_abs: &clips_abs,
        clips_key: &clips_key,
        generic_videos: generic_videos_keys(env),
        env,
    };

    let mut out = Vec::new();
    let specs: [(&str, &str, Layout, Vec<PathBuf>); 7] = [
        ("medal", "Medal", Layout::Medal, medal_candidates(env)),
        (
            "shadowplay",
            "NVIDIA ShadowPlay",
            Layout::Shadowplay,
            shadowplay_candidates(env),
        ),
        (
            "outplayed",
            "Outplayed",
            Layout::Outplayed,
            outplayed_candidates(env),
        ),
        (
            "steelseries",
            "SteelSeries Moments",
            Layout::SteelSeries,
            steelseries_candidates(env),
        ),
        ("obs", "OBS Studio", Layout::Obs, obs_candidates(env)),
        (
            "amd_relive",
            "AMD ReLive",
            Layout::AmdRelive,
            amd_candidates(env),
        ),
        (
            "xbox_game_bar",
            "Xbox Game Bar",
            Layout::XboxGameBar,
            xbox_candidates(env),
        ),
    ];

    for (id, name, expected_layout, candidates) in specs {
        if let Some(src) = scan_standard_source(&ctx, id, name, expected_layout, &candidates) {
            out.push(src);
        }
    }
    if let Some(steam) = scan_steam_source(&ctx) {
        out.push(steam);
    }
    out
}

struct ScanCtx<'ctx> {
    clips_abs: &'ctx Path,
    clips_key: &'ctx str,
    generic_videos: HashSet<String>,
    env: &'ctx DiscoveryEnv,
}

fn generic_videos_keys(env: &DiscoveryEnv) -> HashSet<String> {
    let mut keys = HashSet::new();
    if let Some(videos_dir) = &env.videos_dir {
        keys.insert(path_key(&absolute(videos_dir)));
    }
    if let Some(user_profile) = &env.user_profile {
        keys.insert(path_key(&absolute(&user_profile.join("Videos"))));
    }
    keys
}

const MAX_SCAN_ENTRIES: usize = 5_000;
const MAX_SCAN_DURATION: Duration = Duration::from_secs(2);

struct WalkBudget {
    remaining: usize,
    deadline: Instant,
}

impl WalkBudget {
    fn new() -> WalkBudget {
        WalkBudget {
            remaining: MAX_SCAN_ENTRIES,
            deadline: Instant::now() + MAX_SCAN_DURATION,
        }
    }

    fn exhausted(&self) -> bool {
        self.remaining == 0 || Instant::now() >= self.deadline
    }

    fn take(&mut self) -> bool {
        if self.exhausted() {
            return false;
        }
        self.remaining -= 1;
        true
    }
}

fn scan_standard_source(
    ctx: &ScanCtx<'_>,
    id: &str,
    name: &str,
    expected_layout: Layout,
    candidates: &[PathBuf],
) -> Option<DetectedSource> {
    let mut seen_dirs = HashSet::new();
    let mut seen_files = HashSet::new();
    let mut kept_paths = Vec::new();
    let mut clip_count = 0u64;
    let mut total_bytes = 0u64;
    let mut needs_conv = 0u64;
    let mut budget = WalkBudget::new();

    for raw in candidates {
        if budget.exhausted() {
            break;
        }
        let dir = absolute(&expand_path(raw, ctx.env));
        let key = path_key(&dir);
        if !seen_dirs.insert(key.clone()) || !dir.is_dir() {
            continue;
        }
        if same_path(&dir, ctx.clips_abs) || inside(&dir, ctx.clips_key) {
            continue;
        }
        let is_generic = ctx.generic_videos.contains(&key);
        let mut files = Vec::new();
        walk_videos(&dir, ctx.clips_key, 0, &mut budget, &mut files);
        let mut added_here = 0u64;
        for file in files {
            if is_generic && detect(&file).layout != expected_layout {
                continue;
            }
            if expected_layout == Layout::Medal && layout::medal_track_of(&file).is_some() {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&file) else {
                continue;
            };
            if meta.len() == 0 {
                continue;
            }
            if !seen_files.insert(path_key(&file)) {
                continue;
            }
            clip_count += 1;
            added_here += 1;
            total_bytes += meta.len();
            if needs_conversion(&file) {
                needs_conv += 1;
            }
            if is_generic {
                kept_paths.push(file);
            }
        }
        if added_here > 0 && !is_generic {
            kept_paths.push(dir);
        }
    }

    if clip_count == 0 {
        return None;
    }
    prune_nested_paths(&mut kept_paths);
    Some(DetectedSource {
        id: id.into(),
        name: name.into(),
        paths: kept_paths,
        clip_count,
        total_bytes,
        needs_conversion: needs_conv,
    })
}

fn scan_steam_source(ctx: &ScanCtx<'_>) -> Option<DetectedSource> {
    let mut seen_roots = HashSet::new();
    let mut seen_clips = HashSet::new();
    let mut kept_paths = Vec::new();
    let mut clip_count = 0u64;
    let mut total_bytes = 0u64;
    let mut budget = WalkBudget::new();

    for raw_root in &ctx.env.steam_roots {
        if budget.exhausted() {
            break;
        }
        let root = absolute(&expand_path(raw_root, ctx.env));
        let userdata = root.join("userdata");
        let Ok(users) = std::fs::read_dir(&userdata) else {
            continue;
        };
        for user in users.flatten() {
            if budget.exhausted() {
                break;
            }
            if !user.file_type().is_ok_and(|file_type| file_type.is_dir()) {
                continue;
            }
            let clips_root = user.path().join("gamerecordings").join("clips");
            let root_key = path_key(&clips_root);
            if !seen_roots.insert(root_key.clone()) || !clips_root.is_dir() {
                continue;
            }
            if same_path(&clips_root, ctx.clips_abs) || inside(&clips_root, ctx.clips_key) {
                continue;
            }
            let mut manifests = Vec::new();
            walk_steam(&clips_root, ctx.clips_key, 0, &mut budget, &mut manifests);
            let mut added_here = 0u64;
            for mpd in manifests {
                let Ok(meta) = std::fs::metadata(&mpd) else {
                    continue;
                };
                if meta.len() == 0 {
                    continue;
                }
                if !seen_clips.insert(path_key(&mpd)) {
                    continue;
                }
                clip_count += 1;
                added_here += 1;
                total_bytes += steam_clip_bytes(&mpd);
            }
            if added_here > 0 {
                kept_paths.push(clips_root);
            }
        }
    }

    if clip_count == 0 {
        return None;
    }
    Some(DetectedSource {
        id: "steam".into(),
        name: "Steam Game Recording".into(),
        paths: kept_paths,
        clip_count,
        total_bytes,
        needs_conversion: clip_count,
    })
}

pub(super) fn steam_clip_bytes(mpd: &Path) -> u64 {
    let Some(clip_dir) = steam_clip_dir(mpd) else {
        return std::fs::metadata(mpd).map_or(0, |meta| meta.len());
    };
    let root = match mpd.parent() {
        Some(parent) if !same_path(parent, &clip_dir) => parent.to_path_buf(),
        _ => clip_dir,
    };
    sum_steam_dir(&root, 0)
}

fn sum_steam_dir(dir: &Path, depth: usize) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            if depth < 3 {
                total += sum_steam_dir(&path, depth + 1);
            }
        } else if kind.is_file() {
            let ext_ok = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(ext.to_ascii_lowercase().as_str(), "mpd" | "m4s" | "mp4")
                });
            if ext_ok && let Ok(meta) = entry.metadata() {
                total += meta.len();
            }
        }
    }
    total
}

fn prune_nested_paths(paths: &mut Vec<PathBuf>) {
    let keys: Vec<String> = paths.iter().map(|path| path_key(path)).collect();
    let keep: Vec<bool> = paths
        .iter()
        .enumerate()
        .map(|(idx, path)| {
            !keys
                .iter()
                .enumerate()
                .any(|(other_idx, other)| idx != other_idx && inside(path, other))
        })
        .collect();
    let mut idx = 0;
    paths.retain(|_| {
        let should_keep = keep[idx];
        idx += 1;
        should_keep
    });
}

fn walk_videos(
    dir: &Path,
    skip_key: &str,
    depth: usize,
    budget: &mut WalkBudget,
    out: &mut Vec<PathBuf>,
) {
    if budget.exhausted() || path_key(dir) == skip_key {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !budget.take() {
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if kind.is_symlink() || is_hidden(&entry.file_name().to_string_lossy(), &meta) {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                walk_videos(&path, skip_key, depth + 1, budget, out);
            }
        } else if kind.is_file() && is_video_file(&path) {
            out.push(path);
        }
    }
}

fn walk_steam(
    dir: &Path,
    skip_key: &str,
    depth: usize,
    budget: &mut WalkBudget,
    out: &mut Vec<PathBuf>,
) {
    if budget.exhausted() || path_key(dir) == skip_key {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !budget.take() {
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if kind.is_symlink() || is_hidden(&entry.file_name().to_string_lossy(), &meta) {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            if depth < 4 {
                walk_steam(&path, skip_key, depth + 1, budget, out);
            }
        } else if kind.is_file() && is_steam_manifest(&path) {
            out.push(path);
        }
    }
}
