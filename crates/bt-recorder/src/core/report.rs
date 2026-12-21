use std::time::Duration;

use bt_core::clock::Hns;
use bt_core::ipc::{Event, Problem, ProblemKey, RecorderState, Status};
use bt_core::settings::{CaptureMode, Settings};

use super::Core;
use crate::problems;

impl Core {
    pub(super) fn reload_settings(&mut self, now: Hns) {
        let loaded = match Settings::load(&self.config.paths.settings()) {
            Ok(settings) => settings,
            Err(err) => {
                tracing::warn!("settings reload failed: {err}");
                problems::set(&mut self.problems, problems::settings_unreadable(&err));
                return;
            }
        };
        let invalid = loaded.validate();
        if !invalid.is_empty() {
            let fields: Vec<String> = invalid.into_iter().map(|entry| entry.field).collect();
            problems::set(&mut self.problems, problems::settings_invalid(&fields));
            return;
        }
        problems::clear(&mut self.problems, ProblemKey::Settings);
        let old = std::mem::replace(&mut self.config.settings, loaded);
        if old.library.clips_folder != self.config.settings.library.clips_folder {
            problems::clear(&mut self.problems, ProblemKey::ClipsFolder);
        }
        if old.detection != self.config.settings.detection {
            let config = self.detector_config();
            if let Some(detector) = self.detector.as_mut() {
                detector.set_config(config);
                self.next_detect = Some(now);
            }
        }
        self.sync_detector(now);
        self.detect(now);
        self.failures = 0;
        self.retry_at = None;
        self.failed_spec = None;
        self.handover.keep_apart = true;
        self.evaluate(now);
        self.handover.keep_apart = false;
    }

    pub(super) fn list_candidates(&mut self, now: Hns) {
        let candidates = if let Some(detector) = self.detector.as_ref() {
            detector.candidates()
        } else {
            let mut detector = self.backends.detect.open(self.detector_config());
            detector.tick(Duration::from_nanos(now.0.max(0).cast_unsigned() * 100));
            detector.candidates()
        };
        self.emit(Event::Candidates { candidates });
    }

    pub(super) fn set_profile(&mut self, recording: bool) {
        if self.recording_profile == Some(recording) {
            return;
        }
        let was_recording = self.recording_profile == Some(true);
        self.recording_profile = Some(recording);
        if recording {
            self.backends.platform.recording_profile();
        } else {
            self.backends.platform.idle_profile();
            if was_recording {
                self.backends.platform.trim_memory();
            }
        }
    }

    pub(super) fn sync_profile(&mut self) {
        let recording = self.session.is_some();
        self.set_profile(recording);
    }

    fn state(&self) -> RecorderState {
        if self.paused || (self.away && self.wake_at.is_none()) {
            RecorderState::Paused
        } else if self.away {
            RecorderState::Starting
        } else if self.session.is_some() {
            RecorderState::Recording
        } else if self.starting {
            RecorderState::Starting
        } else if self
            .problems
            .iter()
            .any(|prob| prob.is(ProblemKey::Recording))
        {
            RecorderState::Error
        } else if self.retry_at.is_some() {
            RecorderState::Starting
        } else {
            RecorderState::Idle
        }
    }

    fn situation(&self) -> Option<Problem> {
        let settings = &self.config.settings;
        match settings.capture.mode {
            CaptureMode::Off => Some(problems::capture_off()),
            CaptureMode::Game if !settings.detection.enabled => Some(problems::detection_off()),
            _ => None,
        }
    }

    pub(crate) fn build_status(&self) -> Status {
        let mut status = Status {
            state: self.state(),
            game: self.live_game().cloned(),
            problems: self.problems.clone(),
            ..Status::default()
        };
        if let Some(problem) = self.situation() {
            status.problems.push(problem);
        }
        if let Some(held) = &self.held {
            let earlier = self
                .previous
                .as_ref()
                .map(|previous| previous.buffer.stats());
            let buffer_stats = held.buffer.stats();
            let mut seconds = buffer_stats.seconds;
            status.buffer_bytes = buffer_stats.bytes_used;
            if let Some(earlier) = earlier {
                let window = f64::from(self.config.settings.buffer.seconds);
                seconds = (seconds + earlier.seconds).min(window.max(seconds));
                status.buffer_bytes += earlier.bytes_used;
            }
            status.buffered_seconds = (seconds * 10.0).round() / 10.0;
        }
        if let Some(session) = &self.session {
            let video_stats = session.video.stats();
            status.encoder = Some(video_stats.encoder).filter(|name| !name.is_empty());
            status.width = video_stats.width;
            status.height = video_stats.height;
            status.fps = video_stats.fps;
            status.dropped_frames = video_stats.dropped;
        }
        status
    }

    pub(super) fn publish(&mut self, now: Hns) {
        let status = self.build_status();
        if let Some(status) = self.publisher.offer(status, now) {
            *self.shared.lock() = status.clone();
            self.emit(Event::Status { status });
        }
    }

    pub(super) fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }
}
