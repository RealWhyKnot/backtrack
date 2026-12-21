mod catalog;
mod convert;
mod fsops;
mod index;
mod layout;
mod runner;
mod sources;
mod sources_config;

use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

use bt_core::time::{Civil, now_unix, unix_of};
use serde::{Deserialize, Serialize};

use crate::NewClip;
use crate::files::{absolute, clip_folder, is_hidden, is_video_file, path_key, stamp_text};

pub use convert::{ClipConverter, NoopConverter, needs_conversion};
pub use fsops::{Files, RealFiles};
use index::Index;
pub use layout::{Detected, Layout, detect, is_steam_manifest};
pub use runner::Runner;
pub use sources::{DetectedSource, DiscoveryEnv, discover_sources, discover_sources_in};

const MAX_DEPTH: usize = 8;
const HASH_SPAN: u64 = 1024 * 1024;
const COPY_BUFFER: usize = 4 * 1024 * 1024;
const NAME_TRIES: usize = 20;
const ERROR_FILE_EXISTS: i32 = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownClip {
    pub id: i64,
    pub path: PathBuf,
    pub size: u64,
    pub missing: bool,
}

pub trait Catalog: Sync {
    fn known(&self) -> Result<Vec<KnownClip>, String>;
    fn add(&self, clip: NewClip) -> Result<i64, String>;
    fn relocate(&self, id: i64, to: &Path, game: &str) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    #[default]
    Move,
    Copy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportItem {
    pub source: PathBuf,
    #[serde(default)]
    pub game: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Skip {
    Duplicate { of: PathBuf },
    Track { of: PathBuf },
    InClipsFolder,
    Empty,
}

impl Skip {
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Skip::Duplicate { of } => format!("Same video as {}", of.display()),
            Skip::Track { of } => format!("Separate audio track for {}", of.display()),
            Skip::InClipsFolder => "Already in your clips folder".into(),
            Skip::Empty => "The file is empty".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceProblem {
    pub path: PathBuf,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEntry {
    pub source: PathBuf,
    pub size: u64,
    pub layout: Layout,
    pub detected_game: Option<String>,
    pub game: Option<String>,
    pub created: i64,
    pub destination: Option<PathBuf>,
    pub skip: Option<Skip>,
    pub will_convert: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPlan {
    pub entries: Vec<PlanEntry>,
    pub problems: Vec<SourceProblem>,
    pub files: u32,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportProgress {
    pub files_done: u32,
    pub files_total: u32,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub current: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Moved,
    Copied,
    Skipped,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportResult {
    pub source: PathBuf,
    pub destination: Option<PathBuf>,
    pub game: Option<String>,
    pub outcome: Outcome,
    pub skip: Option<Skip>,
    pub error: Option<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub results: Vec<ImportResult>,
    pub problems: Vec<SourceProblem>,
    pub moved: u32,
    pub copied: u32,
    pub skipped: u32,
    pub failed: u32,
    pub cancelled: u32,
    pub bytes: u64,
}

fn is_importable(path: &Path) -> bool {
    is_video_file(path) || is_steam_manifest(path)
}

fn expand(items: &[ImportItem], clips_dir: &Path) -> (Vec<ImportItem>, Vec<SourceProblem>) {
    let clips_key = path_key(clips_dir);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut problems = Vec::new();
    for item in items {
        let path = absolute(&item.source);
        let mut keep = |source: PathBuf| {
            if seen.insert(path_key(&source)) {
                out.push(ImportItem {
                    source,
                    game: item.game.clone(),
                });
            }
        };
        match std::fs::metadata(&path) {
            Err(err) => problems.push(SourceProblem {
                path,
                error: io_text(&err),
            }),
            Ok(meta) if meta.is_dir() => {
                let mut found = Vec::new();
                walk(&path, &clips_key, 0, &mut found);
                found.sort_by_key(|found_path| path_key(found_path));
                found.into_iter().for_each(&mut keep);
            }
            Ok(meta) if !meta.is_file() || !is_importable(&path) => problems.push(SourceProblem {
                path,
                error: "This isn't a video file.".into(),
            }),
            Ok(_) => keep(path),
        }
    }
    (out, problems)
}

fn walk(dir: &Path, skip_key: &str, depth: usize, out: &mut Vec<PathBuf>) {
    if path_key(dir) == skip_key {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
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
                walk(&path, skip_key, depth + 1, out);
            }
        } else if kind.is_file() && is_importable(&path) {
            out.push(path);
        }
    }
}

fn effective_game(item: &ImportItem, detected: &Detected) -> Option<String> {
    match &item.game {
        None => detected.game.clone(),
        Some(game) => {
            let trimmed = game.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }
}

fn created_time(detected: &Detected, meta: &std::fs::Metadata) -> i64 {
    let from_name = detected.stamp.and_then(Civil::unix);
    let from_file = || {
        meta.created()
            .or_else(|_| meta.modified())
            .map_or_else(|_| now_unix(), unix_of)
    };
    from_name.unwrap_or_else(from_file)
}

#[derive(Clone, Copy)]
enum OutputExt {
    Source,
    Mp4,
}

fn wanted_name(
    source: &Path,
    game: Option<&str>,
    created: i64,
    generated: bool,
    output_ext: OutputExt,
) -> String {
    let ext = match output_ext {
        OutputExt::Mp4 => ".mp4".to_string(),
        OutputExt::Source => source
            .extension()
            .map(|ext| format!(".{}", ext.to_string_lossy().to_lowercase()))
            .unwrap_or_default(),
    };
    let stem = source
        .file_stem()
        .map(|name| bt_core::paths::sanitize_name(&name.to_string_lossy()))
        .unwrap_or_default();
    if generated || stem.is_empty() {
        return format!("{} {}{ext}", clip_folder(game), stamp_text(created));
    }
    format!("{stem}{ext}")
}

fn free_path(path: PathBuf, reserved: &HashSet<String>) -> PathBuf {
    let taken = |candidate: &Path| candidate.exists() || reserved.contains(&path_key(candidate));
    if !taken(&path) {
        return path;
    }
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().into_owned());
    (2..100_000)
        .map(|suffix| {
            path.with_file_name(match &ext {
                Some(ext) => format!("{stem} ({suffix}).{ext}"),
                None => format!("{stem} ({suffix})"),
            })
        })
        .find(|candidate| !taken(candidate))
        .unwrap_or(path)
}

fn inside(path: &Path, dir_key: &str) -> bool {
    let key = path_key(path);
    let dir = dir_key.trim_end_matches('\\');
    key.len() > dir.len() && key.starts_with(dir) && key[dir.len()..].starts_with('\\')
}

struct FoundItem {
    source: PathBuf,
    meta: std::fs::Metadata,
    detected: Detected,
    game: Option<String>,
    size: u64,
    will_convert: bool,
}

struct GameFolders {
    names: HashMap<String, String>,
}

impl GameFolders {
    fn new(clips_dir: &Path, found: &[FoundItem]) -> GameFolders {
        let mut names = HashMap::new();
        let existing = std::fs::read_dir(clips_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned());
        let full = found.iter().filter(|item| !item.detected.squashed_game);
        let squashed = found.iter().filter(|item| item.detected.squashed_game);
        let detected = full.chain(squashed).filter_map(|item| item.game.clone());
        for name in existing.chain(detected) {
            let key = game_key(&name);
            if !key.is_empty() {
                names.entry(key).or_insert(name);
            }
        }
        GameFolders { names }
    }

    fn resolve(&self, game: String) -> String {
        self.names.get(&game_key(&game)).cloned().unwrap_or(game)
    }
}

fn game_key(name: &str) -> String {
    name.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn plan(
    catalog: &dyn Catalog,
    clips_dir: &Path,
    items: &[ImportItem],
) -> Result<ImportPlan, String> {
    plan_with(catalog, clips_dir, items, &NoopConverter)
}

pub fn plan_with(
    catalog: &dyn Catalog,
    clips_dir: &Path,
    items: &[ImportItem],
    converter: &dyn ClipConverter,
) -> Result<ImportPlan, String> {
    let can_convert = converter.available();
    let clips_dir = absolute(clips_dir);
    let clips_key = path_key(&clips_dir);
    let known = catalog.known()?;
    let mut index = Index::new(&known, &clips_dir);
    let mut reserved = HashSet::new();
    let (items, problems) = expand(items, &clips_dir);
    let mut plan = ImportPlan {
        problems,
        ..ImportPlan::default()
    };
    let found = collect_found(&items, can_convert, &mut plan.problems);
    let folders = GameFolders::new(&clips_dir, &found);
    let in_library: HashSet<String> = known
        .iter()
        .filter(|clip| !clip.missing)
        .map(|clip| path_key(&clip.path))
        .collect();
    let pending = pending_entries(found, &folders);
    let (tracks, clips): (Vec<_>, Vec<_>) = pending
        .into_iter()
        .enumerate()
        .partition(|(_, pending_item)| pending_item.2.is_some());
    let mut settled: Vec<(usize, PlanEntry)> = Vec::new();
    let mut by_source: HashMap<String, usize> = HashMap::new();
    for (at, (mut entry, generated, _)) in clips {
        let skip = early_skip(&entry, &clips_key).or_else(|| {
            index
                .duplicate_of(&entry.source)
                .map(|of| Skip::Duplicate { of })
        });
        settle(
            &mut entry,
            skip,
            generated,
            &clips_dir,
            &mut index,
            &mut reserved,
            &mut plan,
        );
        by_source.insert(path_key(&entry.source), settled.len());
        settled.push((at, entry));
    }
    for (at, (mut entry, generated, base)) in tracks {
        let skip = early_skip(&entry, &clips_key)
            .or_else(|| {
                let base = base?;
                let fate = by_source.get(&path_key(&base)).map(|&idx| &settled[idx].1);
                track_skip(base, fate, &in_library, &mut index)
            })
            .or_else(|| {
                index
                    .duplicate_of(&entry.source)
                    .map(|of| Skip::Duplicate { of })
            });
        settle(
            &mut entry,
            skip,
            generated,
            &clips_dir,
            &mut index,
            &mut reserved,
            &mut plan,
        );
        settled.push((at, entry));
    }
    settled.sort_by_key(|(at, _)| *at);
    plan.entries = settled.into_iter().map(|(_, entry)| entry).collect();
    Ok(plan)
}

fn collect_found(
    items: &[ImportItem],
    can_convert: bool,
    problems: &mut Vec<SourceProblem>,
) -> Vec<FoundItem> {
    let mut found = Vec::new();
    for item in items {
        let source = item.source.clone();
        match std::fs::metadata(&source) {
            Ok(meta) => {
                let detected = detect(&source);
                if detected.layout == Layout::Steam && !can_convert {
                    problems.push(SourceProblem {
                        path: source,
                        error: "Install ffmpeg in Settings to convert Steam Game Recording clips."
                            .into(),
                    });
                    continue;
                }
                let game = effective_game(item, &detected);
                let size = if detected.layout == Layout::Steam {
                    if meta.len() == 0 {
                        0
                    } else {
                        sources::steam_clip_bytes(&source)
                    }
                } else {
                    meta.len()
                };
                let will_convert = can_convert && needs_conversion(&source);
                found.push(FoundItem {
                    source,
                    meta,
                    detected,
                    game,
                    size,
                    will_convert,
                });
            }
            Err(err) => problems.push(SourceProblem {
                path: source,
                error: io_text(&err),
            }),
        }
    }
    found
}

fn pending_entries(
    found: Vec<FoundItem>,
    folders: &GameFolders,
) -> Vec<(PlanEntry, bool, Option<PathBuf>)> {
    found
        .into_iter()
        .map(|item| {
            let base = (item.detected.layout == Layout::Medal)
                .then(|| layout::medal_track_of(&item.source))
                .flatten();
            let entry = PlanEntry {
                game: item.game.map(|game| folders.resolve(game)),
                created: created_time(&item.detected, &item.meta),
                size: item.size,
                layout: item.detected.layout,
                detected_game: item.detected.game,
                source: item.source,
                destination: None,
                skip: None,
                will_convert: item.will_convert,
            };
            (entry, item.detected.generated_name, base)
        })
        .collect()
}

fn early_skip(entry: &PlanEntry, clips_key: &str) -> Option<Skip> {
    if inside(&entry.source, clips_key) {
        Some(Skip::InClipsFolder)
    } else if entry.size == 0 {
        Some(Skip::Empty)
    } else {
        None
    }
}

fn track_skip(
    base: PathBuf,
    fate: Option<&PlanEntry>,
    in_library: &HashSet<String>,
    index: &mut Index,
) -> Option<Skip> {
    let of = match fate {
        Some(entry) => match &entry.skip {
            None | Some(Skip::InClipsFolder) => base,
            Some(Skip::Duplicate { of } | Skip::Track { of }) => of.clone(),
            Some(Skip::Empty) => return None,
        },
        None if in_library.contains(&path_key(&base)) => base,
        None => index.duplicate_of(&base)?,
    };
    Some(Skip::Track { of })
}

fn settle(
    entry: &mut PlanEntry,
    skip: Option<Skip>,
    generated: bool,
    clips_dir: &Path,
    index: &mut Index,
    reserved: &mut HashSet<String>,
    plan: &mut ImportPlan,
) {
    if skip.is_some() {
        entry.skip = skip;
        entry.will_convert = false;
        return;
    }
    let game = entry.game.as_deref();
    let folder = clips_dir.join(clip_folder(game));
    let ext_mode = if entry.will_convert {
        OutputExt::Mp4
    } else {
        OutputExt::Source
    };
    let name = wanted_name(&entry.source, game, entry.created, generated, ext_mode);
    let dest = free_path(folder.join(name), reserved);
    reserved.insert(path_key(&dest));
    index.add(&entry.source);
    plan.files += 1;
    plan.bytes += entry.size;
    entry.destination = Some(dest);
}

#[must_use]
pub fn items_for(files: Vec<PathBuf>, game: Option<&str>) -> Vec<ImportItem> {
    files
        .into_iter()
        .map(|source| ImportItem {
            source,
            game: game.map(str::to_string),
        })
        .collect()
}

#[must_use]
pub fn io_text(err: &io::Error) -> String {
    if fsops::is_in_use(err) {
        return "Another app is using this file. Close it there and try again.".into();
    }
    match err.kind() {
        ErrorKind::NotFound => "The file isn't there anymore.".into(),
        ErrorKind::PermissionDenied => "Windows blocked access to this file.".into(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => {
            "The drive with your clips folder is full.".into()
        }
        _ => err.to_string(),
    }
}
