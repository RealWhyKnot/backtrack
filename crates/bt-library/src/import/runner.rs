use std::collections::{HashMap, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::fsops::{self, Files, RealFiles};
use super::{
    COPY_BUFFER, Catalog, ClipConverter, ERROR_FILE_EXISTS, ImportItem, ImportMode, ImportProgress,
    ImportReport, ImportResult, Layout, NAME_TRIES, NoopConverter, Outcome, PlanEntry, Skip,
    free_path, io_text, is_steam_manifest, plan_with,
};
use crate::files::{clip_folder, path_key};
use crate::{ClipSource, NewClip, Probe};

pub struct Runner<'src> {
    pub catalog: &'src dyn Catalog,
    pub probe: &'src dyn Probe,
    pub files: &'src dyn Files,
    pub cancel: &'src AtomicBool,
    pub progress: &'src dyn Fn(&ImportProgress),
}

struct Placed {
    destination: PathBuf,
    outcome: Outcome,
    note: Option<String>,
}

enum Failure {
    Cancelled,
    Error(String),
}

impl Runner<'_> {
    pub fn run(
        &self,
        clips_dir: &Path,
        items: &[ImportItem],
        mode: ImportMode,
    ) -> Result<ImportReport, String> {
        self.run_with(clips_dir, items, mode, &NoopConverter)
    }

    pub fn run_with(
        &self,
        clips_dir: &Path,
        items: &[ImportItem],
        mode: ImportMode,
        converter: &dyn ClipConverter,
    ) -> Result<ImportReport, String> {
        let plan = plan_with(self.catalog, clips_dir, items, converter)?;
        let known: HashMap<String, i64> = self
            .catalog
            .known()?
            .into_iter()
            .map(|clip| (path_key(&clip.path), clip.id))
            .collect();
        let mut report = ImportReport {
            problems: plan.problems,
            ..ImportReport::default()
        };
        let mut progress = ImportProgress {
            files_total: plan.files,
            bytes_total: plan.bytes,
            ..ImportProgress::default()
        };
        let mut buf: Vec<u8> = Vec::new();
        let mut reserved = HashSet::new();
        let mut placed_at: HashMap<String, PathBuf> = HashMap::new();
        for entry in plan.entries {
            let mut result = ImportResult {
                source: entry.source.clone(),
                destination: None,
                game: entry.game.clone(),
                outcome: Outcome::Skipped,
                skip: entry.skip.clone(),
                error: None,
                note: None,
            };
            let Some(dest) = entry.destination.clone() else {
                report.skipped += 1;
                report.results.push(result);
                continue;
            };
            if self.cancel.load(Ordering::SeqCst) {
                result.outcome = Outcome::Cancelled;
                report.cancelled += 1;
                report.results.push(result);
                continue;
            }
            progress.current = Some(entry.source.clone());
            (self.progress)(&progress);
            let start_bytes = progress.bytes_done;
            let placed = if entry.will_convert && converter.available() {
                self.convert_and_place(&entry, dest, &mut reserved, converter)
            } else {
                self.place(&entry, dest, mode, &mut buf, &mut reserved, &mut progress)
            };
            match placed {
                Ok(placed) => {
                    placed_at.insert(path_key(&entry.source), placed.destination.clone());
                    let saved = self.record(
                        &entry,
                        &placed.destination,
                        placed.outcome == Outcome::Moved,
                        &known,
                    );
                    result.note = placed.note.or(saved.err());
                    result.destination = Some(placed.destination);
                    result.outcome = placed.outcome;
                    match placed.outcome {
                        Outcome::Moved => report.moved += 1,
                        _ => report.copied += 1,
                    }
                    report.bytes += entry.size;
                }
                Err(Failure::Cancelled) => {
                    result.outcome = Outcome::Cancelled;
                    report.cancelled += 1;
                }
                Err(Failure::Error(err)) => {
                    result.outcome = Outcome::Failed;
                    result.error = Some(err);
                    report.failed += 1;
                }
            }
            if result.outcome == Outcome::Cancelled {
                progress.bytes_done = start_bytes;
            } else {
                progress.bytes_done = start_bytes + entry.size;
                progress.files_done += 1;
            }
            report.results.push(result);
        }
        for result in &mut report.results {
            if let Some(Skip::Duplicate { of } | Skip::Track { of }) = &mut result.skip
                && let Some(placed) = placed_at.get(&path_key(of))
            {
                of.clone_from(placed);
            }
        }
        progress.current = None;
        (self.progress)(&progress);
        Ok(report)
    }

    fn record(
        &self,
        entry: &PlanEntry,
        dest: &Path,
        moved: bool,
        known: &HashMap<String, i64>,
    ) -> Result<(), String> {
        let game = clip_folder(entry.game.as_deref());
        let existing = known.get(&path_key(&entry.source)).copied();
        let saved = if let (true, Some(id)) = (moved, existing) {
            self.catalog.relocate(id, dest, &game)
        } else {
            let title = match entry.layout {
                Layout::Other => entry
                    .source
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                _ => String::new(),
            };
            self.catalog
                .add(NewClip {
                    path: dest.to_path_buf(),
                    game,
                    title,
                    created: entry.created,
                    facts: self.probe.probe(dest).unwrap_or_default(),
                    source: ClipSource::Imported,
                    parent_id: None,
                })
                .map(|_| ())
        };
        saved.map_err(|err| {
            format!("The video is in your clips folder but couldn't be added to the library: {err}")
        })
    }

    fn place(
        &self,
        entry: &PlanEntry,
        dest: PathBuf,
        mode: ImportMode,
        buf: &mut Vec<u8>,
        reserved: &mut HashSet<String>,
        progress: &mut ImportProgress,
    ) -> Result<Placed, Failure> {
        if is_steam_manifest(&entry.source) {
            return Err(Failure::Error(
                "Steam Game Recording clips must be converted before importing.".into(),
            ));
        }
        let fail = |err: &io::Error| Failure::Error(io_text(err));
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|err| fail(&err))?;
        }
        if mode == ImportMode::Move {
            match rename_free(self.files, &entry.source, dest.clone(), reserved) {
                Ok(destination) => {
                    return Ok(Placed {
                        destination,
                        outcome: Outcome::Moved,
                        note: None,
                    });
                }
                Err(err) if fsops::is_cross_device(&err) => {}
                Err(err) => return Err(fail(&err)),
            }
        }
        if buf.is_empty() {
            buf.resize(COPY_BUFFER, 0);
        }
        let mut on_bytes = |bytes_copied: u64| {
            progress.bytes_done += bytes_copied;
            (self.progress)(progress);
        };
        let part = match fsops::copy_verified(&entry.source, &dest, buf, &mut on_bytes, self.cancel)
        {
            Ok(part) => part,
            Err(fsops::CopyError::Cancelled) => return Err(Failure::Cancelled),
            Err(fsops::CopyError::SizeChanged) => {
                return Err(Failure::Error(
                    "The copy didn't match the original's size, so the original was kept. Try again.".into(),
                ));
            }
            Err(fsops::CopyError::Io(err)) => return Err(fail(&err)),
        };
        let destination =
            rename_free(&RealFiles, part.path(), dest, reserved).map_err(|err| fail(&err))?;
        part.keep();
        Ok(finalize_placement(
            &entry.source,
            entry.layout,
            destination,
            mode,
        ))
    }

    fn convert_and_place(
        &self,
        entry: &PlanEntry,
        dest: PathBuf,
        reserved: &mut HashSet<String>,
        converter: &dyn ClipConverter,
    ) -> Result<Placed, Failure> {
        let fail = |err: &io::Error| Failure::Error(io_text(err));
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|err| fail(&err))?;
        }
        let part = fsops::open_part_file(&dest).map_err(|err| fail(&err))?;
        if let Err(err) = converter.convert_to_mp4(&entry.source, part.path(), self.cancel) {
            if self.cancel.load(Ordering::SeqCst) {
                return Err(Failure::Cancelled);
            }
            return Err(Failure::Error(err));
        }
        if self.cancel.load(Ordering::SeqCst) {
            return Err(Failure::Cancelled);
        }
        let out_meta = std::fs::metadata(part.path()).map_err(|err| fail(&err))?;
        if out_meta.len() == 0 {
            return Err(Failure::Error("Converted video file is empty.".into()));
        }
        if let Ok(src_meta) = std::fs::metadata(&entry.source)
            && let Ok(out_file) = std::fs::OpenOptions::new().write(true).open(part.path())
        {
            let _ = out_file.set_times(fsops::file_times(&src_meta));
        }
        let destination =
            rename_free(&RealFiles, part.path(), dest, reserved).map_err(|err| fail(&err))?;
        part.keep();
        Ok(Placed {
            destination,
            outcome: Outcome::Copied,
            note: None,
        })
    }
}

fn finalize_placement(
    source: &Path,
    layout: Layout,
    destination: PathBuf,
    mode: ImportMode,
) -> Placed {
    if mode == ImportMode::Copy || layout == Layout::Steam || is_steam_manifest(source) {
        return Placed {
            destination,
            outcome: Outcome::Copied,
            note: None,
        };
    }
    match std::fs::remove_file(source) {
        Ok(()) => Placed {
            destination,
            outcome: Outcome::Moved,
            note: None,
        },
        Err(err) => Placed {
            destination,
            outcome: Outcome::Copied,
            note: Some(format!(
                "Copied, but the original couldn't be removed. {}",
                io_text(&err)
            )),
        },
    }
}

fn rename_free(
    files: &dyn Files,
    from: &Path,
    mut to: PathBuf,
    reserved: &mut HashSet<String>,
) -> io::Result<PathBuf> {
    for _ in 0..NAME_TRIES {
        match files.rename(from, &to) {
            Ok(()) => {
                reserved.insert(path_key(&to));
                return Ok(to);
            }
            Err(err)
                if err.kind() == ErrorKind::AlreadyExists
                    || err.raw_os_error() == Some(ERROR_FILE_EXISTS) =>
            {
                reserved.insert(path_key(&to));
                to = free_path(to, reserved);
            }
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::from(ErrorKind::AlreadyExists))
}
