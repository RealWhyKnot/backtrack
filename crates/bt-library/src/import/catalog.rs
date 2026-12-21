use std::path::{Path, PathBuf};

use rusqlite::params;

use super::{Catalog, KnownClip};
use crate::db::source_text;
use crate::files::{absolute, file_name_text, mtime_ms};
use crate::{ClipSource, Library, NewClip};

impl Library {
    fn known_clips(&self) -> crate::Result<Vec<KnownClip>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT id, path, size, missing FROM clips")?
            .query_map([], |row| {
                let path: String = row.get(1)?;
                let size: i64 = row.get(2)?;
                Ok(KnownClip {
                    id: row.get(0)?,
                    path: PathBuf::from(path),
                    size: size.max(0).cast_unsigned(),
                    missing: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn relocate_clip(&self, id: i64, to: &Path, game: &str) -> crate::Result<()> {
        let to = absolute(to);
        let (size, mtime) = match std::fs::metadata(&to) {
            Ok(meta) => (meta.len().cast_signed(), mtime_ms(&meta)),
            Err(_) => (0, 0),
        };
        let source = source_text(ClipSource::Imported);
        self.immediate(|tx| {
            let from: String = tx.query_row(
                "SELECT path FROM clips WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )?;
            let stale = tx.execute(
                "DELETE FROM clips WHERE path = ?1 AND id <> ?2",
                params![to.to_string_lossy(), id],
            )?;
            if stale > 0 {
                tracing::info!(
                    "dropped the old library row for {}, its file was gone",
                    to.display()
                );
                tx.execute(
                    "DELETE FROM projects WHERE path = ?1 AND path <> ?2",
                    params![to.to_string_lossy(), from],
                )?;
            }
            tx.execute(
                "UPDATE clips SET path = ?2, file_name = ?3, game = ?4, size = ?5, mtime = ?6, source = ?7,
                 missing = 0 WHERE id = ?1",
                params![
                    id,
                    to.to_string_lossy(),
                    file_name_text(&to),
                    game.trim(),
                    size,
                    mtime,
                    source
                ],
            )?;
            tx.execute(
                "UPDATE OR REPLACE projects SET path = ?2 WHERE path = ?1",
                params![from, to.to_string_lossy()],
            )?;
            Ok(())
        })
    }
}

impl Catalog for Library {
    fn known(&self) -> Result<Vec<KnownClip>, String> {
        self.known_clips()
            .map_err(|err| format!("Couldn't read the library: {err}"))
    }

    fn add(&self, clip: NewClip) -> Result<i64, String> {
        Library::add(self, &clip)
            .map_err(|err| format!("Couldn't add the clip to the library: {err}"))
    }

    fn relocate(&self, id: i64, to: &Path, game: &str) -> Result<(), String> {
        self.relocate_clip(id, to, game)
            .map_err(|err| format!("Couldn't save the clip's new place in the library: {err}"))
    }
}
