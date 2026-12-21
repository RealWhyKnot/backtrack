use std::path::{Component, Path, PathBuf};

use bt_core::time::{CLIP_FORMAT, Civil};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layout {
    Shadowplay,
    Medal,
    XboxGameBar,
    AmdRelive,
    Obs,
    Outplayed,
    SteelSeries,
    Steam,
    Backtrack,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub layout: Layout,
    pub game: Option<String>,
    pub stamp: Option<Civil>,
    pub generated_name: bool,
    pub squashed_game: bool,
}

const DESKTOP: &str = "Desktop";
const DASH_LEN: usize = 19;

#[must_use]
pub fn is_steam_manifest(path: &Path) -> bool {
    steam_clip_info(path).is_some()
}

pub(super) fn steam_clip_dir(path: &Path) -> Option<PathBuf> {
    steam_clip_info(path).map(|(_, _, dir)| dir)
}

#[must_use]
pub fn detect(path: &Path) -> Detected {
    if let Some(found) = steam(path) {
        return found;
    }
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = strip_copy_number(stem.trim());
    let parent = folder_name(path, 1);
    if let Some(found) = medal(path, stem) {
        return found;
    }
    if let Some(found) = steelseries(path, stem) {
        return found;
    }
    if let Some(found) = outplayed(path, stem) {
        return found;
    }
    if let Some((game, stamp)) = shadowplay(stem) {
        return named(Layout::Shadowplay, game, stamp);
    }
    if let Some((game, stamp)) = amd_relive(stem) {
        return named(Layout::AmdRelive, game, stamp);
    }
    if let Some((prefix, stamp)) = dash_stamp(stem) {
        return match prefix {
            None => named(Layout::Obs, "", stamp),
            Some(prefix_name) if prefix_name.eq_ignore_ascii_case("Replay") => {
                named(Layout::Obs, "", stamp)
            }
            Some(prefix_name)
                if parent
                    .as_deref()
                    .is_some_and(|folder| folder.eq_ignore_ascii_case("Captures")) =>
            {
                named(Layout::XboxGameBar, prefix_name, stamp)
            }
            Some(prefix_name)
                if parent.as_deref().is_some_and(|folder| {
                    folder.eq_ignore_ascii_case(&bt_core::paths::sanitize_name(prefix_name))
                }) =>
            {
                named(Layout::Backtrack, prefix_name, stamp)
            }
            Some(_) => Detected {
                layout: Layout::Other,
                game: None,
                stamp: Some(stamp),
                generated_name: false,
                squashed_game: false,
            },
        };
    }
    Detected {
        layout: Layout::Other,
        game: None,
        stamp: None,
        generated_name: false,
        squashed_game: false,
    }
}

fn named(layout: Layout, game: &str, stamp: Civil) -> Detected {
    Detected {
        layout,
        game: game_name(game),
        stamp: Some(stamp),
        generated_name: true,
        squashed_game: false,
    }
}

fn game_name(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && !text.eq_ignore_ascii_case(DESKTOP)).then(|| text.to_string())
}

fn folder_name(path: &Path, up: usize) -> Option<String> {
    path.ancestors()
        .nth(up)
        .and_then(|ancestor| ancestor.file_name())
        .map(|name| name.to_string_lossy().into_owned())
}

fn strip_copy_number(stem: &str) -> &str {
    let Some(open) = stem.rfind(" (") else {
        return stem;
    };
    let inner = &stem[open + 2..];
    match inner.strip_suffix(')') {
        Some(num) if !num.is_empty() && num.bytes().all(|byte| byte.is_ascii_digit()) => {
            &stem[..open]
        }
        _ => stem,
    }
}

fn split_tail(text: &str, len: usize) -> Option<(&str, &str)> {
    let at = text.len().checked_sub(len)?;
    if !text.is_char_boundary(at) {
        return None;
    }
    let (head, tail) = text.split_at(at);
    tail.is_ascii().then_some((head, tail))
}

fn strip_suffix_ignore_case<'text>(text: &'text str, suffix: &str) -> Option<&'text str> {
    let (head, tail) = split_tail(text, suffix.len())?;
    tail.eq_ignore_ascii_case(suffix).then_some(head)
}

fn parse(text: &str, formats: &[&str]) -> Option<Civil> {
    formats.iter().find_map(|fmt| Civil::parse(text, fmt))
}

fn shadowplay(stem: &str) -> Option<(&str, Civil)> {
    let base = strip_suffix_ignore_case(stem, ".DVR").unwrap_or(stem);
    let (rest, fraction) = base.rsplit_once('.')?;
    if fraction.is_empty()
        || fraction.len() > 3
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let (head, tail) = split_tail(rest, 22)?;
    let stamp = parse(
        tail.strip_prefix(' ')?,
        &["%Y.%m.%d - %H.%M.%S", "%m.%d.%Y - %H.%M.%S"],
    )?;
    (!head.trim().is_empty()).then_some((head, stamp))
}

fn amd_relive(stem: &str) -> Option<(&str, Civil)> {
    [19, 16].into_iter().find_map(|len| {
        let (head, tail) = split_tail(stem, len)?;
        let head = head.strip_suffix('_')?;
        let stamp = parse(tail, &["%Y.%m.%d-%H.%M.%S", "%Y.%m.%d-%H.%M"])?;
        let game = strip_suffix_ignore_case(head, "_replay").unwrap_or(head);
        (!game.trim().is_empty()).then_some((game, stamp))
    })
}

fn dash_stamp(stem: &str) -> Option<(Option<&str>, Civil)> {
    let (head, tail) = split_tail(stem, DASH_LEN)?;
    let stamp = Civil::parse(tail, CLIP_FORMAT)?;
    if head.is_empty() {
        return Some((None, stamp));
    }
    let prefix = head.strip_suffix(' ')?.trim();
    Some(((!prefix.is_empty()).then_some(prefix), stamp))
}

fn medal(path: &Path, stem: &str) -> Option<Detected> {
    let parent = folder_name(path, 1)?;
    let up = folder_name(path, 2)?;
    let is_root = |name: &str| name.to_ascii_lowercase().contains("medal");
    let folder_game = if up.eq_ignore_ascii_case("Clips")
        && folder_name(path, 3).is_some_and(|root| is_root(&root))
    {
        Some(parent)
    } else if parent.eq_ignore_ascii_case("Edits") && is_root(&up) {
        None
    } else {
        return None;
    };
    let named = medal_name(medal_track(stem).unwrap_or(stem));
    let stamp = named.map(|(_, parsed)| parsed);
    let game = match &folder_game {
        Some(folder) => game_name(folder),
        None => named.and_then(|(game_part, _)| game_name(game_part.trim_matches('_'))),
    };
    Some(Detected {
        layout: Layout::Medal,
        game,
        stamp,
        generated_name: stamp.is_some(),
        squashed_game: folder_game.is_none(),
    })
}

fn medal_name(stem: &str) -> Option<(&str, Civil)> {
    let rest = strip_prefix_ignore_case(stem, "MedalTV")?;
    let bytes = rest.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        for len in [17, 14] {
            let Some(at) = index.checked_sub(len).filter(|at| *at >= start) else {
                continue;
            };
            let digits = &rest[at..at + 14];
            if !digits.starts_with("20") {
                continue;
            }
            let Some(stamp) = Civil::parse(digits, "%Y%m%d%H%M%S") else {
                continue;
            };
            let game = &rest[..at];
            if !game.trim_matches('_').trim().is_empty() {
                return Some((game, stamp));
            }
        }
    }
    None
}

fn strip_prefix_ignore_case<'text>(text: &'text str, prefix: &str) -> Option<&'text str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

const MEDAL_TRACKS: [&str; 3] = ["_Discord", "_Game", "_Mic"];

fn medal_track(stem: &str) -> Option<&str> {
    MEDAL_TRACKS
        .iter()
        .find_map(|suffix| strip_suffix_ignore_case(stem, suffix))
        .filter(|base| !base.is_empty())
}

pub(super) fn medal_track_of(path: &Path) -> Option<PathBuf> {
    let stem = path.file_stem()?.to_string_lossy();
    let base = medal_track(&stem)?;
    let ext = path.extension()?.to_string_lossy();
    let clip = path.with_file_name(format!("{base}.{ext}"));
    clip.is_file().then_some(clip)
}

fn dir_names(path: &Path) -> Vec<String> {
    let Some(parent) = path.parent() else {
        return Vec::new();
    };
    parent
        .components()
        .filter_map(|comp| match comp {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn outplayed_name(stem: &str) -> Option<(&str, Civil)> {
    for (idx, _) in stem.match_indices('_') {
        let after = &stem[idx + 1..];
        if after.len() < DASH_LEN || !after.is_char_boundary(DASH_LEN) {
            continue;
        }
        let (candidate, trailing) = after.split_at(DASH_LEN);
        if !candidate.is_ascii() {
            continue;
        }
        if !trailing.is_empty() && !matches!(trailing.as_bytes()[0], b'-' | b'_' | b'.' | b' ') {
            continue;
        }
        if let Some(stamp) = parse(candidate, &["%m-%d-%Y_%H-%M-%S", "%Y-%m-%d_%H-%M-%S"]) {
            let game = stem[..idx].trim();
            if !game.is_empty() {
                return Some((game, stamp));
            }
        }
    }
    None
}

fn outplayed(path: &Path, stem: &str) -> Option<Detected> {
    let dirs = dir_names(path);
    let pos = dirs
        .iter()
        .rposition(|dir| dir.eq_ignore_ascii_case("Outplayed"));
    let folder_game = pos.and_then(|idx| dirs.get(idx + 1)).cloned();
    let named = outplayed_name(stem);
    if pos.is_none() && named.is_none() {
        return None;
    }
    let stamp = named.map(|(_, parsed)| parsed);
    let game = folder_game
        .as_deref()
        .and_then(game_name)
        .or_else(|| named.and_then(|(game_part, _)| game_name(game_part)));
    Some(Detected {
        layout: Layout::Outplayed,
        game,
        stamp,
        generated_name: stamp.is_some(),
        squashed_game: false,
    })
}

fn steelseries(path: &Path, stem: &str) -> Option<Detected> {
    let dirs = dir_names(path);
    let moments_pos = dirs
        .iter()
        .rposition(|dir| dir.eq_ignore_ascii_case("Moments"));
    let steel_pos = dirs
        .iter()
        .rposition(|dir| dir.eq_ignore_ascii_case("SteelSeries"));
    let anchor = moments_pos.or(steel_pos)?;
    let folder_game = dirs.get(anchor + 1).cloned();
    let named = outplayed_name(stem);
    let stamp = named.map(|(_, parsed)| parsed);
    let game = folder_game
        .as_deref()
        .and_then(game_name)
        .or_else(|| named.and_then(|(game_part, _)| game_name(game_part)));
    Some(Detected {
        layout: Layout::SteelSeries,
        game,
        stamp,
        generated_name: stamp.is_some(),
        squashed_game: false,
    })
}

fn parse_steam_clip_dir(name: &str) -> Option<(&str, Civil)> {
    let rest = strip_prefix_ignore_case(name, "clip_")?;
    let (appid, tail) = rest.split_once('_')?;
    if appid.is_empty() || !appid.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if tail.len() != 15 || !tail.is_ascii() {
        return None;
    }
    let stamp = Civil::parse(tail, "%Y%m%d_%H%M%S")?;
    Some((appid, stamp))
}

fn steam_clip_info(path: &Path) -> Option<(String, Civil, PathBuf)> {
    let file = path.file_name()?.to_string_lossy();
    if !file.eq_ignore_ascii_case("session.mpd") {
        return None;
    }
    if let Some(parent_name) = folder_name(path, 1)
        && let Some((appid, stamp)) = parse_steam_clip_dir(&parent_name)
    {
        return Some((appid.to_string(), stamp, path.parent()?.to_path_buf()));
    }
    if folder_name(path, 2)
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("video"))
        && let Some(clip_name) = folder_name(path, 3)
        && let Some((appid, stamp)) = parse_steam_clip_dir(&clip_name)
    {
        return Some((
            appid.to_string(),
            stamp,
            path.ancestors().nth(3)?.to_path_buf(),
        ));
    }
    None
}

fn steam(path: &Path) -> Option<Detected> {
    let (appid, stamp, clip_dir) = steam_clip_info(path)?;
    let game = resolve_steam_game(&clip_dir, &appid).unwrap_or_else(|| format!("Steam {appid}"));
    Some(Detected {
        layout: Layout::Steam,
        game: Some(game),
        stamp: Some(stamp),
        generated_name: true,
        squashed_game: false,
    })
}

fn resolve_steam_game(clip_dir: &Path, appid: &str) -> Option<String> {
    let manifest_name = format!("appmanifest_{appid}.acf");
    let mut userdata_parent = None;
    for ancestor in clip_dir.ancestors().take(7) {
        for candidate in [
            ancestor.join("steamapps").join(&manifest_name),
            ancestor.join(&manifest_name),
        ] {
            if let Some(name) = read_acf_game_name(&candidate) {
                return Some(name);
            }
        }
        if userdata_parent.is_none()
            && ancestor
                .file_name()
                .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("userdata"))
        {
            userdata_parent = ancestor.parent().map(Path::to_path_buf);
        }
    }
    if let Some(root) = userdata_parent {
        for vdf in [
            root.join("steamapps").join("libraryfolders.vdf"),
            root.join("config").join("libraryfolders.vdf"),
        ] {
            if let Ok(text) = std::fs::read_to_string(&vdf) {
                for folder in vdf_library_folders(&text) {
                    let candidate = PathBuf::from(folder).join("steamapps").join(&manifest_name);
                    if let Some(name) = read_acf_game_name(&candidate) {
                        return Some(name);
                    }
                }
            }
        }
    }
    None
}

fn read_acf_game_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let pairs = vdf_quoted_pairs(&text);
    pairs
        .into_iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("name"))
        .map(|(_, val)| val.trim().to_string())
        .filter(|val| !val.is_empty())
}

fn vdf_library_folders(text: &str) -> Vec<String> {
    vdf_quoted_pairs(text)
        .into_iter()
        .filter(|(key, val)| {
            key.eq_ignore_ascii_case("path")
                || (key.parse::<u32>().is_ok() && val.contains(['\\', '/', ':']))
        })
        .map(|(_, val)| val.trim().to_string())
        .filter(|val| !val.is_empty())
        .collect()
}

fn vdf_quoted_pairs(text: &str) -> Vec<(String, String)> {
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    let mut out = Vec::new();
    let mut pending: Option<String> = None;
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '/' {
            chars.next();
            if chars.peek() == Some(&'/') {
                for ch in chars.by_ref() {
                    if ch == '\n' {
                        break;
                    }
                }
            }
            continue;
        }
        if ch == '{' || ch == '}' {
            chars.next();
            pending = None;
            continue;
        }
        if ch == '"' {
            chars.next();
            let word = vdf_quoted(&mut chars);
            match pending.take() {
                Some(key) => out.push((key, word)),
                None => pending = Some(word),
            }
            continue;
        }
        chars.next();
    }
    out
}

fn vdf_quoted(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => break,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => break,
            },
            other => out.push(other),
        }
    }
    out
}
