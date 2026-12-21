mod db;
mod files;
pub mod import;
mod scan;
mod trash;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{
    Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter,
};
use serde::{Deserialize, Serialize};

pub use db::REBUILT;
use files::unique_path;
pub use scan::Probe;
pub use trash::{RecycleBin, Trash};

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("{0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("That clip isn't in the library anymore.")]
    NotFound,
    #[error("The library file is damaged. Close Backtrack and open it again to rebuild it.")]
    Damaged(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<Output> = std::result::Result<Output, LibraryError>;

const TITLE_MAX: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipSource {
    #[default]
    Backtrack,
    Imported,
    Export,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaFacts {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub audio_tracks: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: i64,
    pub path: PathBuf,
    pub game: String,
    pub title: String,
    pub created: i64,
    pub size: u64,
    pub facts: MediaFacts,
    pub favorite: bool,
    pub source: ClipSource,
    pub parent_id: Option<i64>,
    pub missing: bool,
    pub tags: Vec<String>,
    pub has_thumbnail: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewClip {
    pub path: PathBuf,
    pub game: String,
    pub title: String,
    pub created: i64,
    pub facts: MediaFacts,
    pub source: ClipSource,
    pub parent_id: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipPatch {
    pub title: Option<String>,
    pub game: Option<String>,
    pub favorite: Option<bool>,
    pub tags: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Newest,
    Oldest,
    Longest,
    Largest,
    Title,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Query {
    pub search: String,
    pub game: Option<String>,
    pub favorites_only: bool,
    pub include_missing: bool,
    pub sort: Sort,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameCount {
    pub game: String,
    pub clips: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanReport {
    pub added: u32,
    pub updated: u32,
    pub missing: u32,
    pub returned: u32,
}

pub struct Library {
    conn: Mutex<Connection>,
    trash: Box<dyn Trash>,
}

impl Library {
    pub fn open(path: &Path) -> Result<Library> {
        Library::open_with(path, Box::new(RecycleBin))
    }

    pub fn open_with(path: &Path, trash: Box<dyn Trash>) -> Result<Library> {
        Ok(Library {
            conn: Mutex::new(db::open_or_rebuild(path)?),
            trash,
        })
    }

    pub fn open_without_rebuild(path: &Path) -> Result<Library> {
        Ok(Library {
            conn: Mutex::new(db::open(path)?),
            trash: Box::new(RecycleBin),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn immediate<Output>(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> Result<Output>,
    ) -> Result<Output> {
        run_immediate(&mut self.conn(), work)
    }

    pub fn take_notice(&self) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("DELETE FROM notices RETURNING text", [], |row| row.get(0))
            .optional()?)
    }

    pub fn add(&self, clip: &NewClip) -> Result<i64> {
        let path = files::absolute(&clip.path);
        let (size, mtime) = match std::fs::metadata(&path) {
            Ok(meta) => (meta.len().cast_signed(), files::mtime_ms(&meta)),
            Err(_) => (0, 0),
        };
        let title = match fit_title(&clip.title) {
            fitted if fitted.is_empty() => path
                .file_stem()
                .map(|stem| fit_title(&stem.to_string_lossy()))
                .unwrap_or_default(),
            fitted => fitted,
        };
        let path_text = path.to_string_lossy().into_owned();
        let row = db::ClipInsert {
            path: &path,
            game: clip.game.trim(),
            title: &title,
            created: clip.created,
            facts: &clip.facts,
            size,
            mtime,
            source: clip.source,
            parent_id: clip.parent_id,
        };
        let conn = self.conn();
        let id = conn.query_row(
            &db::ClipInsert::sql(
                "ON CONFLICT(path) DO UPDATE SET file_name = excluded.file_name, game = excluded.game,
                 title = excluded.title, created = excluded.created, duration = excluded.duration,
                 width = excluded.width, height = excluded.height, fps = excluded.fps, codec = excluded.codec,
                 audio_tracks = excluded.audio_tracks, size = excluded.size, mtime = excluded.mtime,
                 source = excluded.source, parent_id = excluded.parent_id, missing = 0
             RETURNING id",
            ),
            row.params(),
            |row| row.get(0),
        )?;
        conn.execute(
            "UPDATE projects SET clip_id = ?1 WHERE path = ?2",
            params![id, path_text],
        )?;
        drop(conn);
        Ok(id)
    }

    pub fn get(&self, id: i64) -> Result<Option<Clip>> {
        let sql = format!("SELECT {} FROM clips c WHERE c.id = ?1", db::CLIP_COLUMNS);
        Ok(self
            .conn()
            .prepare_cached(&sql)?
            .query_row(params![id], db::clip_row)
            .optional()?)
    }

    pub fn find_by_path(&self, path: &Path) -> Result<Option<Clip>> {
        let sql = format!("SELECT {} FROM clips c WHERE c.path = ?1", db::CLIP_COLUMNS);
        Ok(self
            .conn()
            .prepare_cached(&sql)?
            .query_row(params![files::path_text(path)], db::clip_row)
            .optional()?)
    }

    pub fn list(&self, query: &Query) -> Result<Vec<Clip>> {
        let mut filters: Vec<String> = Vec::new();
        let mut values: Vec<rusqlite::types::Value> = Vec::new();
        if !query.include_missing {
            filters.push("c.missing = 0".into());
        }
        if let Some(game) = &query.game {
            values.push(game.trim().to_string().into());
            filters.push(format!("c.game = ?{} COLLATE NOCASE", values.len()));
        }
        if query.favorites_only {
            filters.push("c.favorite = 1".into());
        }
        for word in query.search.split_whitespace() {
            values.push(db::fold(word).into());
            filters.push(format!("instr(c.search, ?{}) > 0", values.len()));
        }
        let order = match query.sort {
            Sort::Newest => "c.created DESC, c.id DESC",
            Sort::Oldest => "c.created ASC, c.id ASC",
            Sort::Longest => "c.duration DESC, c.created DESC, c.id DESC",
            Sort::Largest => "c.size DESC, c.created DESC, c.id DESC",
            Sort::Title => "c.title COLLATE NOCASE ASC, c.created DESC, c.id DESC",
        };
        let limit = if query.limit == 0 {
            -1
        } else {
            i64::from(query.limit)
        };
        let filter = if filters.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", filters.join(" AND "))
        };
        let sql = format!(
            "SELECT {} FROM clips c {filter} ORDER BY {order} LIMIT {limit} OFFSET {}",
            db::CLIP_COLUMNS,
            query.offset
        );
        Ok(self
            .conn()
            .prepare_cached(&sql)?
            .query_map(params_from_iter(values), db::clip_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn games(&self) -> Result<Vec<GameCount>> {
        Ok(self
            .conn()
            .prepare_cached(
                "SELECT MIN(game), COUNT(*) FROM clips WHERE missing = 0 AND game <> ''
                 GROUP BY game COLLATE NOCASE ORDER BY MIN(game) COLLATE NOCASE",
            )?
            .query_map([], |row| {
                Ok(GameCount {
                    game: row.get(0)?,
                    clips: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn update(&self, id: i64, patch: &ClipPatch) -> Result<Clip> {
        let title = patch.title.as_deref().map(checked_title).transpose()?;
        self.immediate(|tx| {
            if let Some(title) = &title {
                tx.execute(
                    "UPDATE clips SET title = ?2 WHERE id = ?1",
                    params![id, title],
                )?;
            }
            if let Some(game) = &patch.game {
                tx.execute(
                    "UPDATE clips SET game = ?2 WHERE id = ?1",
                    params![id, game.trim()],
                )?;
            }
            if let Some(favorite) = patch.favorite {
                tx.execute(
                    "UPDATE clips SET favorite = ?2 WHERE id = ?1",
                    params![id, favorite],
                )?;
            }
            if let Some(tags) = &patch.tags {
                let json = serde_json::to_string(&clean_tags(tags)).unwrap_or_else(|_| "[]".into());
                tx.execute(
                    "UPDATE clips SET tags = ?2 WHERE id = ?1",
                    params![id, json],
                )?;
            }
            Ok(())
        })?;
        self.get(id)?.ok_or(LibraryError::NotFound)
    }

    pub fn rename_file(&self, id: i64, new_title: &str) -> Result<Clip> {
        let clip = self.get(id)?.ok_or(LibraryError::NotFound)?;
        if clip.missing || !clip.path.is_file() {
            return Err(LibraryError::Other(
                "The file isn't there anymore, so it can't be renamed.".into(),
            ));
        }
        let title = checked_title(new_title)?;
        let stem = bt_core::paths::sanitize_name(&title);
        let name = match clip.path.extension() {
            Some(ext) => format!("{stem}.{}", ext.to_string_lossy()),
            None => stem,
        };
        let target = unique_path(clip.path.with_file_name(name), Some(&clip.path));
        let moved = target != clip.path;
        if moved {
            std::fs::rename(&clip.path, &target)?;
        }
        let saved = self.save_rename(id, &clip.path, &target, &title);
        if let Err(err) = saved {
            if moved && let Err(back) = std::fs::rename(&target, &clip.path) {
                tracing::error!(
                    "couldn't rename {} back to {} after the library update failed ({err}): {back}",
                    target.display(),
                    clip.path.display()
                );
                return Err(LibraryError::Other(format!(
                    "The file is now called {}, but the library couldn't be updated: {err}",
                    files::file_name_text(&target)
                )));
            }
            return Err(err);
        }
        self.get(id)?.ok_or(LibraryError::NotFound)
    }

    fn save_rename(&self, id: i64, from: &Path, to: &Path, title: &str) -> Result<()> {
        self.immediate(|tx| {
            tx.execute(
                "UPDATE clips SET path = ?2, file_name = ?3, title = ?4 WHERE id = ?1",
                params![id, to.to_string_lossy(), files::file_name_text(to), title],
            )?;
            tx.execute(
                "UPDATE OR REPLACE projects SET path = ?2 WHERE path = ?1",
                params![from.to_string_lossy(), to.to_string_lossy()],
            )?;
            Ok(())
        })
    }

    pub fn delete(&self, id: i64, delete_file: bool) -> Result<()> {
        let Some(clip) = self.get(id)? else {
            return Ok(());
        };
        let project = delete_file.then_some(clip.path.as_path());
        let recycle = delete_file && clip.path.exists();
        if recycle {
            let mut conn = self.conn();
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            remove_rows(&tx, id, project)?;
            tx.rollback()?;
            drop(conn);
            self.trash
                .recycle(&clip.path)
                .map_err(LibraryError::Other)?;
        }
        let mut conn = self.conn();
        let removed = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .and_then(|tx| {
                remove_rows(&tx, id, project)?;
                tx.commit()
            });
        if let Err(err) = removed {
            if recycle {
                let _ = conn.execute("UPDATE clips SET missing = 1 WHERE id = ?1", params![id]);
                drop(conn);
            }
            return Err(err.into());
        }
        Ok(())
    }

    pub fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT jpeg FROM thumbnails WHERE clip_id = ?1")?
            .query_row(params![id], |row| row.get(0))
            .optional()?)
    }

    pub fn set_thumbnail(&self, id: i64, jpeg: &[u8]) -> Result<()> {
        let changed = self.conn().execute(
            "INSERT INTO thumbnails (clip_id, jpeg) SELECT id, ?2 FROM clips WHERE id = ?1
             ON CONFLICT(clip_id) DO UPDATE SET jpeg = excluded.jpeg",
            params![id, jpeg],
        )?;
        match changed {
            0 => Err(LibraryError::NotFound),
            _ => Ok(()),
        }
    }

    pub fn save_project(&self, source: &Path, json: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO projects (path, clip_id, edit, updated)
             VALUES (?1, (SELECT id FROM clips WHERE path = ?1), ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET clip_id = excluded.clip_id, edit = excluded.edit,
                 updated = excluded.updated",
            params![files::path_text(source), json, db::now()],
        )?;
        Ok(())
    }

    pub fn load_project(&self, source: &Path) -> Result<Option<String>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT edit FROM projects WHERE path = ?1")?
            .query_row(params![files::path_text(source)], |row| row.get(0))
            .optional()?)
    }

    pub fn scan(
        &self,
        clips_dir: &Path,
        watch_folders: &[PathBuf],
        probe: &dyn Probe,
    ) -> Result<ScanReport> {
        scan::scan(self, clips_dir, watch_folders, probe)
    }
}

fn run_immediate<Output>(
    conn: &mut Connection,
    work: impl FnOnce(&Transaction<'_>) -> Result<Output>,
) -> Result<Output> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = work(&tx)?;
    tx.commit()?;
    Ok(out)
}

fn remove_rows(conn: &Connection, id: i64, project: Option<&Path>) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM clips WHERE id = ?1", params![id])?;
    if let Some(path) = project {
        conn.execute(
            "DELETE FROM projects WHERE path = ?1",
            params![path.to_string_lossy()],
        )?;
    }
    Ok(())
}

fn fit_title(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    title
        .chars()
        .take(TITLE_MAX)
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn checked_title(title: &str) -> Result<String> {
    match fit_title(title) {
        fitted if fitted.is_empty() => Err(LibraryError::Other("Type a name for the clip.".into())),
        fitted => Ok(fitted),
    }
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.split_whitespace().collect::<Vec<_>>().join(" ");
        if !tag.is_empty()
            && !out
                .iter()
                .any(|existing| existing.to_lowercase() == tag.to_lowercase())
        {
            out.push(tag);
        }
    }
    out
}

#[must_use]
pub fn clip_path(clips_dir: &Path, game: Option<&str>, created: i64) -> PathBuf {
    files::clip_path(clips_dir, game, created)
}
