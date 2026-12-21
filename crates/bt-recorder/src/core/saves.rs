use std::collections::VecDeque;
use std::sync::Arc;

use bt_core::clock::Hns;
use bt_core::ipc::{Event, ProblemKey};

use super::{Core, Held, MIN_PREVIOUS, SAVE_SETTLE, after};
use crate::problems;
use crate::save::{self, SaveJob, SaveOutcome};

#[derive(Default)]
pub(super) struct Saves {
    pub(super) running: bool,
    pub(super) waiting: VecDeque<(u32, Hns)>,
    pub(super) queue: VecDeque<SaveJob>,
}

impl Saves {
    pub(super) fn busy(&self) -> bool {
        self.running || !self.waiting.is_empty() || !self.queue.is_empty()
    }
}

impl Core {
    pub(crate) fn save_done(&mut self, outcome: SaveOutcome) {
        let now = self.now();
        self.saves.running = false;
        match outcome {
            SaveOutcome::Saved {
                path,
                game,
                seconds,
                library_error,
            } => {
                tracing::info!("saved {} ({seconds:.1} s)", path.display());
                problems::clear(&mut self.problems, ProblemKey::ClipsFolder);
                match library_error {
                    Some(error) => {
                        problems::set(&mut self.problems, problems::library_failed(&path, &error));
                    }
                    None => self.problems.retain(|prob| prob.key != problems::LIBRARY),
                }
                self.emit(Event::ClipSaved {
                    path: path.to_string_lossy().into_owned(),
                    game,
                    seconds,
                });
            }
            SaveOutcome::Failed { error } => {
                tracing::warn!("save failed: {error}");
                self.emit(Event::ClipFailed { error });
            }
            SaveOutcome::FolderFailed { error } => {
                tracing::warn!("save failed: {error}");
                problems::set(&mut self.problems, problems::clips_folder(&error));
                self.emit(Event::ClipFailed { error });
            }
        }
        self.emit(Event::LibraryChanged);
        self.next_save();
        if !self.saves.busy() {
            self.retired.clear();
            self.expire_linger(now);
        }
        self.sync_profile();
        self.publish(now);
    }

    pub(super) fn request_save(&mut self, seconds: Option<u32>, now: Hns) {
        let seconds = seconds
            .unwrap_or(self.config.settings.buffer.seconds)
            .max(1);
        let live_audio = self
            .session
            .as_ref()
            .is_some_and(|session| session.audio.is_some());
        if live_audio && self.held.is_some() {
            self.saves
                .waiting
                .push_back((seconds, after(now, SAVE_SETTLE)));
        } else {
            self.save(seconds, now);
        }
    }

    pub(super) fn settled_saves(&mut self, due_by: Hns) {
        let now = self.now();
        while let Some(&(seconds, due)) = self.saves.waiting.front() {
            if due > due_by {
                break;
            }
            self.saves.waiting.pop_front();
            self.save(seconds, now);
        }
    }

    fn save(&mut self, seconds: u32, now: Hns) {
        self.catch_up();
        self.trim_previous(now);
        let wanted = f64::from(seconds);
        let covered = self
            .held
            .as_ref()
            .map_or(0.0, |held| held.buffer.stats().seconds);
        let mut jobs = Vec::new();
        let mut error = None;
        let earlier = (wanted - covered).ceil();
        if let Some(previous) = self.previous.as_ref().filter(|_| earlier >= MIN_PREVIOUS) {
            match self.job_from(previous, earlier) {
                Ok(job) => jobs.extend(job),
                Err(err) => error = Some(err),
            }
        }
        if let Some(held) = &self.held {
            match self.job_from(held, wanted) {
                Ok(job) => jobs.extend(job),
                Err(err) => error = Some(err),
            }
        }
        if jobs.is_empty() {
            let error = match error {
                Some(err) if self.held.is_some() => problems::snapshot_failed(&err.to_string()),
                _ => problems::NOTHING_TO_SAVE.into(),
            };
            self.emit(Event::ClipFailed { error });
            return;
        }
        match error.filter(|err| err.kind() != std::io::ErrorKind::NotFound) {
            Some(err) => {
                tracing::warn!("saving the clip without the part that couldn't be read: {err}");
                problems::set(
                    &mut self.problems,
                    problems::clip_part_missing(&err.to_string()),
                );
            }
            None => self.problems.retain(|prob| prob.key != problems::CLIP_PART),
        }
        tracing::info!(
            "saving {seconds} s at {:.1} in {} clips",
            now.as_secs_f64(),
            jobs.len()
        );
        self.saves.queue.extend(jobs);
        self.next_save();
    }

    fn job_from(&self, held: &Held, seconds: f64) -> std::io::Result<Option<SaveJob>> {
        let source = held.buffer.snapshot(seconds)?;
        if source.packets().is_empty() {
            return Ok(None);
        }
        Ok(Some(SaveJob {
            source,
            game: held.game.as_ref().map(|game| game.name.clone()),
            clips_dir: self.config.settings.library.clips_dir(),
            created: self.backends.clock.wall(),
        }))
    }

    fn catch_up(&mut self) {
        let video = self.video_events();
        for _ in 0..video.len() {
            match video.try_recv() {
                Ok(event) => self.video_event(Some(event)),
                Err(_) => break,
            }
        }
        let audio = self.audio_events();
        for _ in 0..audio.len() {
            match audio.try_recv() {
                Ok(event) => self.audio_event(Some(event)),
                Err(_) => break,
            }
        }
    }

    fn next_save(&mut self) {
        if self.saves.running {
            return;
        }
        let Some(job) = self.saves.queue.pop_front() else {
            return;
        };
        self.saves.running = true;
        save::spawn(
            job,
            Arc::clone(&self.backends.saver),
            Arc::clone(&self.backends.clips),
            self.save_tx.clone(),
        );
    }
}
