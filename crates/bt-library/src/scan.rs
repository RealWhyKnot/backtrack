use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bt_core::temp::{STALE_AFTER, is_part_name, remove_parts};
use bt_num::saturate;
use rusqlite::params;

use crate::db::ClipInsert;
use crate::files::{absolute, is_hidden, is_video_file, mtime_ms, path_key, stamp_from_name};
use crate::{ClipSource, Library, MediaFacts, Result, ScanReport};

const MAX_DEPTH: usize = 4;
const BATCH: usize = 64;
const PROBE_THREADS: usize = 4;

pub trait Probe: Sync {
    fn probe(&self, path: &Path) -> Option<MediaFacts>;
}

struct Known {
    id: i64,
    path: PathBuf,
    size: i64,
    mtime: i64,
    missing: bool,
}

struct Found {
    path: PathBuf,
    size: i64,
    mtime: i64,
    game: String,
    source: ClipSource,
}

enum Work {
    Add(Found),
    Update {
        id: i64,
        found: Found,
        was_missing: bool,
    },
    Returned(i64),
    Missing(i64),
}

pub(crate) fn scan(
    lib: &Library,
    clips_dir: &Path,
    watch_folders: &[PathBuf],
    probe: &dyn Probe,
) -> Result<ScanReport> {
    let known = load_known(lib)?;
    let mut seen = HashSet::new();
    let mut work = Vec::new();
    let mut roots = vec![(absolute(clips_dir), true)];
    roots.extend(watch_folders.iter().map(|folder| (absolute(folder), false)));
    let mut parts = Vec::new();
    for (root, is_clips_dir) in &roots {
        let mut found = Vec::new();
        walk(root, root, *is_clips_dir, 0, &mut found, &mut parts);
        for item in found {
            let key = path_key(&item.path);
            if !seen.insert(key.clone()) {
                continue;
            }
            match known.get(&key) {
                None => work.push(Work::Add(item)),
                Some(entry) if entry.size != item.size || entry.mtime != item.mtime => {
                    work.push(Work::Update {
                        id: entry.id,
                        found: item,
                        was_missing: entry.missing,
                    });
                }
                Some(entry) if entry.missing => work.push(Work::Returned(entry.id)),
                Some(_) => {}
            }
        }
    }
    remove_parts(&parts, STALE_AFTER);
    for (key, entry) in &known {
        if seen.contains(key) {
            continue;
        }
        match (entry.missing, std::fs::metadata(&entry.path)) {
            (false, Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
                work.push(Work::Missing(entry.id));
            }
            (true, Ok(meta)) if meta.is_file() => {
                let (size, mtime) = (meta.len().cast_signed(), mtime_ms(&meta));
                if size != entry.size || mtime != entry.mtime {
                    work.push(Work::Update {
                        id: entry.id,
                        found: Found {
                            path: entry.path.clone(),
                            size,
                            mtime,
                            game: String::new(),
                            source: ClipSource::Imported,
                        },
                        was_missing: true,
                    });
                } else {
                    work.push(Work::Returned(entry.id));
                }
            }
            _ => {}
        }
    }
    let mut report = ScanReport::default();
    for chunk in work.chunks(BATCH) {
        let facts = probe_all(chunk, probe);
        write_batch(lib, chunk, &facts, &mut report)?;
    }
    Ok(report)
}

fn probe_all(chunk: &[Work], probe: &dyn Probe) -> Vec<Option<MediaFacts>> {
    let one = |item: &Work| match item {
        Work::Add(found) | Work::Update { found, .. } => probe.probe(&found.path),
        _ => None,
    };
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(PROBE_THREADS);
    if workers < 2 || chunk.len() < 2 {
        return chunk.iter().map(one).collect();
    }
    let per = chunk.len().div_ceil(workers);
    std::thread::scope(|scope| {
        chunk
            .chunks(per)
            .map(|part| {
                let handle = std::thread::Builder::new()
                    .name("library-probe".into())
                    .spawn_scoped(scope, move || part.iter().map(one).collect::<Vec<_>>());
                (part.len(), handle)
            })
            .flat_map(|(len, handle)| {
                handle
                    .ok()
                    .and_then(|thread| thread.join().ok())
                    .unwrap_or_else(|| vec![None; len])
            })
            .collect()
    })
}

fn load_known(lib: &Library) -> Result<HashMap<String, Known>> {
    Ok(lib
        .conn()
        .prepare_cached("SELECT id, path, size, mtime, missing FROM clips")?
        .query_map([], |row| {
            let path: String = row.get(1)?;
            let known = Known {
                id: row.get(0)?,
                path: PathBuf::from(path),
                size: row.get(2)?,
                mtime: row.get(3)?,
                missing: row.get(4)?,
            };
            Ok((path_key(&known.path), known))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?)
}

fn walk(
    root: &Path,
    dir: &Path,
    is_clips_dir: bool,
    depth: usize,
    out: &mut Vec<Found>,
    parts: &mut Vec<PathBuf>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if is_hidden(&name, &meta) {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                walk(root, &path, is_clips_dir, depth + 1, out, parts);
            }
            continue;
        }
        if kind.is_file() && is_part_name(&entry.file_name()) {
            parts.push(path);
            continue;
        }
        if !kind.is_file() || !is_video_file(&path) {
            continue;
        }
        let game = if is_clips_dir {
            path.strip_prefix(root)
                .ok()
                .and_then(|rel| {
                    let mut parts = rel.components();
                    let first = parts.next()?;
                    parts
                        .next()
                        .map(|_| first.as_os_str().to_string_lossy().into_owned())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        out.push(Found {
            size: meta.len().cast_signed(),
            mtime: mtime_ms(&meta),
            path,
            game,
            source: if is_clips_dir {
                ClipSource::Backtrack
            } else {
                ClipSource::Imported
            },
        });
    }
}

fn write_batch(
    lib: &Library,
    chunk: &[Work],
    facts: &[Option<MediaFacts>],
    report: &mut ScanReport,
) -> Result<()> {
    lib.immediate(|tx| {
        for (item, facts) in chunk.iter().zip(facts) {
            match item {
                Work::Add(found) => {
                    let facts = facts.clone().unwrap_or_default();
                    let stem = found
                        .path
                        .file_stem()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let created = stamp_from_name(&stem).unwrap_or(found.mtime / 1000);
                    let row = ClipInsert {
                        path: &found.path,
                        game: &found.game,
                        title: &stem,
                        created,
                        facts: &facts,
                        size: found.size,
                        mtime: found.mtime,
                        source: found.source,
                        parent_id: None,
                    };
                    let inserted = tx.execute(
                        &ClipInsert::sql("ON CONFLICT(path) DO NOTHING"),
                        row.params(),
                    )?;
                    report.added += saturate::<u32, _>(inserted);
                }
                Work::Update {
                    id,
                    found,
                    was_missing,
                } => {
                    match facts {
                        Some(media) => tx.execute(
                            "UPDATE clips SET size = ?2, mtime = ?3, missing = 0, duration = ?4, width = ?5, height = ?6,
                                 fps = ?7, codec = ?8, audio_tracks = ?9
                             WHERE id = ?1",
                            params![
                                id,
                                found.size,
                                found.mtime,
                                media.duration,
                                media.width,
                                media.height,
                                media.fps,
                                media.codec,
                                media.audio_tracks
                            ],
                        )?,
                        None => tx.execute(
                            "UPDATE clips SET size = ?2, mtime = ?3, missing = 0 WHERE id = ?1",
                            params![id, found.size, found.mtime],
                        )?,
                    };
                    tx.execute("DELETE FROM thumbnails WHERE clip_id = ?1", params![id])?;
                    report.updated += 1;
                    if *was_missing {
                        report.returned += 1;
                    }
                }
                Work::Returned(id) => {
                    report.returned += saturate::<u32, _>(
                        tx.execute("UPDATE clips SET missing = 0 WHERE id = ?1", params![id])?,
                    );
                }
                Work::Missing(id) => {
                    report.missing += saturate::<u32, _>(tx.execute(
                        "UPDATE clips SET missing = 1 WHERE id = ?1 AND missing = 0",
                        params![id],
                    )?);
                }
            }
        }
        Ok(())
    })
}
