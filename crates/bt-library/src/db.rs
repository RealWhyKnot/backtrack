use std::path::{Path, PathBuf};
use std::time::Duration;

use bt_num::saturate;
use rusqlite::functions::FunctionFlags;
use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, Row, TransactionBehavior};

use crate::files::file_name_text;
use crate::{Clip, ClipSource, LibraryError, MediaFacts, Result};

pub(crate) const MIGRATIONS: &[&str] = &[
    r"
CREATE TABLE clips (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE COLLATE NOCASE,
    file_name TEXT NOT NULL,
    game TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL,
    duration REAL NOT NULL DEFAULT 0,
    width INTEGER NOT NULL DEFAULT 0,
    height INTEGER NOT NULL DEFAULT 0,
    fps REAL NOT NULL DEFAULT 0,
    codec TEXT NOT NULL DEFAULT '',
    audio_tracks INTEGER NOT NULL DEFAULT 0,
    size INTEGER NOT NULL DEFAULT 0,
    mtime INTEGER NOT NULL DEFAULT 0,
    favorite INTEGER NOT NULL DEFAULT 0,
    source TEXT NOT NULL DEFAULT 'backtrack',
    parent_id INTEGER REFERENCES clips(id) ON DELETE SET NULL,
    missing INTEGER NOT NULL DEFAULT 0,
    tags TEXT NOT NULL DEFAULT '[]',
    added INTEGER NOT NULL
);
CREATE INDEX clips_created ON clips(created, id);
CREATE INDEX clips_game ON clips(game COLLATE NOCASE, created);
CREATE INDEX clips_favorite ON clips(favorite, created);
CREATE INDEX clips_parent ON clips(parent_id);
CREATE TABLE thumbnails (
    clip_id INTEGER PRIMARY KEY REFERENCES clips(id) ON DELETE CASCADE,
    jpeg BLOB NOT NULL
);
CREATE TABLE projects (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE COLLATE NOCASE,
    clip_id INTEGER REFERENCES clips(id) ON DELETE SET NULL,
    edit TEXT NOT NULL,
    updated INTEGER NOT NULL
);
",
    r"
ALTER TABLE clips ADD COLUMN search TEXT NOT NULL DEFAULT '';
UPDATE clips SET search = bt_fold(title, game, tags, file_name);
CREATE TRIGGER clips_search_insert AFTER INSERT ON clips BEGIN
    UPDATE clips SET search = bt_fold(NEW.title, NEW.game, NEW.tags, NEW.file_name) WHERE id = NEW.id;
END;
CREATE TRIGGER clips_search_update AFTER UPDATE OF title, game, tags, file_name ON clips BEGIN
    UPDATE clips SET search = bt_fold(NEW.title, NEW.game, NEW.tags, NEW.file_name) WHERE id = NEW.id;
END;
CREATE TABLE notices (
    id INTEGER PRIMARY KEY,
    text TEXT NOT NULL
);
",
];

pub(crate) fn schema_version() -> i64 {
    saturate(MIGRATIONS.len())
}

pub const REBUILT: &str = "The library file was damaged, so Backtrack rebuilt it from your clips folder. Favorites and custom titles were lost.";

const KEEP_BROKEN: usize = 3;

pub(crate) fn open_or_rebuild(path: &Path) -> Result<Connection> {
    let err = match open(path) {
        Err(err) if is_damage(&err) => err,
        other => return other,
    };
    tracing::error!("{} is damaged ({err}), rebuilding it", path.display());
    let moved = match set_aside(path) {
        Ok(moved) => moved,
        Err(move_err) => {
            tracing::error!("couldn't move the damaged library aside: {move_err}");
            return Err(err);
        }
    };
    tracing::warn!(
        "moved the damaged library to {}; favorites, titles and project links are lost",
        moved.display()
    );
    prune_broken(path);
    let conn = open(path)?;
    conn.execute("INSERT INTO notices (text) VALUES (?1)", [REBUILT])?;
    Ok(conn)
}

fn is_damage(err: &LibraryError) -> bool {
    match err {
        LibraryError::Damaged(_) => true,
        LibraryError::Db(rusqlite::Error::SqliteFailure(failure, _)) => {
            matches!(
                failure.code,
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
            )
        }
        _ => false,
    }
}

fn side_file(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let stamp = bt_core::time::compact_stamp();
    let mut target = side_file(path, &format!(".broken-{stamp}"));
    let mut index = 1;
    while target.exists()
        || side_file(&target, "-wal").exists()
        || side_file(&target, "-shm").exists()
    {
        target = side_file(path, &format!(".broken-{stamp}-{index}"));
        index += 1;
    }
    place_aside(path, &target)?;
    Ok(target)
}

fn place_aside(path: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::rename(path, target)?;
    if let Err(err) = move_sidecars(path, target) {
        if let Err(undo) = std::fs::rename(target, path) {
            tracing::error!(
                "couldn't put {} back after moving its journal failed: {undo}",
                path.display()
            );
        }
        return Err(err);
    }
    Ok(())
}

fn move_sidecars(path: &Path, target: &Path) -> std::io::Result<()> {
    let wal = side_file(path, "-wal");
    let wal_dest = side_file(target, "-wal");
    let moved_wal = if wal.exists() {
        std::fs::rename(&wal, &wal_dest)?;
        true
    } else {
        false
    };
    let shm = side_file(path, "-shm");
    if shm.exists()
        && let Err(err) = std::fs::remove_file(&shm)
    {
        if moved_wal && let Err(undo) = std::fs::rename(&wal_dest, &wal) {
            tracing::error!(
                "couldn't put {} back after removing {} failed: {undo}",
                wal.display(),
                shm.display()
            );
        }
        return Err(err);
    }
    Ok(())
}

fn prune_broken(path: &Path) {
    let Some(name) = path.file_name() else {
        return;
    };
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{}.broken-", name.to_string_lossy());
    let mut files: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            let stamp = file.strip_prefix(&prefix)?;
            let stamp = stamp.strip_suffix("-wal").unwrap_or(stamp).to_string();
            Some((stamp, entry.path()))
        })
        .collect();
    let mut stamps: Vec<String> = files.iter().map(|(stamp, _)| stamp.clone()).collect();
    stamps.sort_by(|left, right| stamp_order(right).cmp(&stamp_order(left)));
    stamps.dedup();
    stamps.truncate(KEEP_BROKEN);
    files.retain(|(stamp, _)| !stamps.contains(stamp));
    for (_, file) in files {
        match std::fs::remove_file(&file) {
            Ok(()) => tracing::info!("removed old damaged library {}", file.display()),
            Err(err) => tracing::warn!("couldn't remove {}: {err}", file.display()),
        }
    }
}

fn stamp_order(stamp: &str) -> (&str, u32) {
    match stamp.split_at_checked(18) {
        Some((time, rest)) => (time, rest.trim_start_matches('-').parse().unwrap_or(0)),
        None => (stamp, 0),
    }
}

pub(crate) fn open(path: &Path) -> Result<Connection> {
    if let Some(dir) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir)?;
    }
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.create_scalar_function(
        "bt_fold",
        -1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let mut parts = Vec::with_capacity(ctx.len());
            for index in 0..ctx.len() {
                parts.push(ctx.get::<Option<String>>(index)?.unwrap_or_default());
            }
            Ok(fold(&parts.join("\n")))
        },
    )?;
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
    conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
    check(&conn)?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn check(conn: &Connection) -> Result<()> {
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for table in &tables {
        if table == "thumbnails" {
            conn.query_row("SELECT count(*) FROM thumbnails", [], |_| Ok(()))?;
            continue;
        }
        let found: Vec<String> = conn
            .prepare(&format!(
                "PRAGMA quick_check(\"{}\")",
                table.replace('"', "\"\"")
            ))?
            .query_map([], |row| row.get(0))?
            .take(3)
            .collect::<rusqlite::Result<_>>()?;
        if found.len() != 1 || found[0] != "ok" {
            return Err(LibraryError::Damaged(found.join("; ")));
        }
    }
    Ok(())
}

pub(crate) fn fold(text: &str) -> String {
    text.to_lowercase().replace('\u{3c2}', "\u{3c3}")
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > schema_version() {
        return Err(LibraryError::Other(
            "The library was made by a newer version of Backtrack. Update Backtrack to open it."
                .into(),
        ));
    }
    for (index, sql) in MIGRATIONS
        .iter()
        .enumerate()
        .skip(saturate::<usize, _>(version.max(0)))
    {
        tx.execute_batch(sql)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", index + 1))?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) const CLIP_COLUMNS: &str = "c.id, c.path, c.game, c.title, c.created, c.size, c.duration, c.width, \
    c.height, c.fps, c.codec, c.audio_tracks, c.favorite, c.source, c.parent_id, c.missing, c.tags, \
    EXISTS(SELECT 1 FROM thumbnails t WHERE t.clip_id = c.id) AS has_thumbnail";

pub(crate) fn clip_row(row: &Row) -> rusqlite::Result<Clip> {
    let path: String = row.get("path")?;
    let source: String = row.get("source")?;
    let tags: String = row.get("tags")?;
    let count = |name: &str| row.get::<_, i64>(name).map(|val| val.max(0));
    Ok(Clip {
        id: row.get("id")?,
        path: PathBuf::from(path),
        game: row.get("game")?,
        title: row.get("title")?,
        created: row.get("created")?,
        size: (count("size")?).cast_unsigned(),
        facts: MediaFacts {
            duration: row.get("duration")?,
            width: saturate::<u32, _>(count("width")?),
            height: saturate::<u32, _>(count("height")?),
            fps: row.get("fps")?,
            codec: row.get("codec")?,
            audio_tracks: saturate::<u32, _>(count("audio_tracks")?),
        },
        favorite: row.get("favorite")?,
        source: source_from_text(&source),
        parent_id: row.get("parent_id")?,
        missing: row.get("missing")?,
        tags: serde_json::from_str(&tags).unwrap_or_default(),
        has_thumbnail: row.get("has_thumbnail")?,
    })
}

pub(crate) struct ClipInsert<'clip> {
    pub path: &'clip Path,
    pub game: &'clip str,
    pub title: &'clip str,
    pub created: i64,
    pub facts: &'clip MediaFacts,
    pub size: i64,
    pub mtime: i64,
    pub source: ClipSource,
    pub parent_id: Option<i64>,
}

const INSERT_CLIP: &str = "INSERT INTO clips (path, file_name, game, title, created, duration, width, height, fps, \
    codec, audio_tracks, size, mtime, source, parent_id, added) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)";

impl ClipInsert<'_> {
    pub(crate) fn sql(on_conflict: &str) -> String {
        format!("{INSERT_CLIP} {on_conflict}")
    }

    pub(crate) fn params(&self) -> impl rusqlite::Params {
        let facts = self.facts;
        let values: [Value; 16] = [
            self.path.to_string_lossy().into_owned().into(),
            file_name_text(self.path).into(),
            self.game.to_string().into(),
            self.title.to_string().into(),
            self.created.into(),
            facts.duration.into(),
            facts.width.into(),
            facts.height.into(),
            facts.fps.into(),
            facts.codec.clone().into(),
            facts.audio_tracks.into(),
            self.size.into(),
            self.mtime.into(),
            source_text(self.source).to_string().into(),
            self.parent_id.into(),
            now().into(),
        ];
        rusqlite::params_from_iter(values)
    }
}

pub(crate) fn source_text(source: ClipSource) -> &'static str {
    match source {
        ClipSource::Backtrack => "backtrack",
        ClipSource::Imported => "imported",
        ClipSource::Export => "export",
    }
}

fn source_from_text(text: &str) -> ClipSource {
    match text {
        "imported" => ClipSource::Imported,
        "export" => ClipSource::Export,
        _ => ClipSource::Backtrack,
    }
}

pub(crate) fn now() -> i64 {
    bt_core::time::now_unix()
}
