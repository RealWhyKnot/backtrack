use std::time::Duration;

use bt_core::clock::Hns;
use bt_core::game::Game;
use bt_core::ipc::{Problem, ProblemKey};
use bt_core::media::VideoCodec;
use bt_core::settings::{CaptureMode, CodecChoice, EncodeDevice, Encoder};
use bt_video::{VideoStats, codec_label};
use crossbeam_channel::{bounded, never, unbounded};

use super::{Core, Session, VIDEO_PACKET_QUEUE, after, backoff};
use crate::plan::{self, FIRST_AUDIO_TRACK, SessionSpec, VIDEO_TRACK, Want};
use crate::problems;
use crate::save;

impl Core {
    pub(super) fn detect(&mut self, now: Hns) {
        let Some(detector) = self.detector.as_mut() else {
            self.next_detect = None;
            return;
        };
        for event in detector.tick(Duration::from_nanos(now.0.max(0).cast_unsigned() * 100)) {
            tracing::info!("detection: {event:?}");
        }
        self.games = detector.current();
        self.next_detect = Some(after(now, detector.next_tick_in()));
        let keep = self
            .game
            .as_ref()
            .and_then(|current| self.games.iter().find(|game| game.pid == current.pid));
        let platform = &self.backends.platform;
        let rank = |game: &Game| (platform.window_open(game.window), game.score);
        let best = self.games.iter().rev().max_by_key(|game| rank(game));
        self.game = match (keep, best) {
            (Some(kept), Some(best)) if rank(best) > rank(kept) => Some(best),
            (Some(kept), _) => Some(kept),
            (None, best) => best,
        }
        .cloned();
    }

    pub(super) fn live_game(&self) -> Option<&Game> {
        self.game
            .as_ref()
            .filter(|game| self.backends.platform.window_open(game.window))
    }

    pub(super) fn detector_config(&self) -> bt_detect::Config {
        bt_detect::Config {
            settings: self.config.settings.detection.clone(),
            cache_dir: self.config.paths.games_cache(),
            own_exe: self.config.own_exe.clone(),
        }
    }

    fn wants_detector(&self) -> bool {
        let settings = &self.config.settings;
        settings.capture.mode == CaptureMode::Game && settings.detection.enabled
    }

    pub(super) fn sync_detector(&mut self, now: Hns) {
        match (self.wants_detector(), self.detector.is_some()) {
            (true, false) => {
                self.detector = Some(self.backends.detect.open(self.detector_config()));
                self.next_detect = Some(now);
            }
            (false, true) => {
                self.detector = None;
                self.next_detect = None;
                self.games.clear();
                self.game = None;
            }
            _ => {}
        }
    }

    fn want(&self) -> Option<Want> {
        let platform = &self.backends.platform;
        plan::want(
            &self.config.settings,
            self.paused || self.away,
            self.live_game(),
            |hwnd| platform.monitor_of_window(hwnd),
        )
    }

    pub(super) fn evaluate(&mut self, now: Hns) {
        let want = self.want();
        let running = self.session.as_ref().map(|session| &session.spec);
        match (running, want) {
            (Some(spec), Some(want)) if *spec == want.spec => {
                if let Some(held) = self.held.as_mut() {
                    held.game = want.game;
                }
            }
            (Some(spec), Some(want))
                if spec.pid == want.spec.pid && spec.video == want.spec.video =>
            {
                self.apply_live(want, now);
            }
            (Some(spec), Some(want)) => {
                tracing::info!("session settings changed, restarting");
                let restarting_video = spec.video != want.spec.video;
                self.stop_session();
                let keep_apart = std::mem::replace(&mut self.handover.keep_apart, true);
                self.handover.restarting_video = restarting_video;
                self.try_start(want, now);
                self.handover.keep_apart = keep_apart;
                self.handover.restarting_video = false;
            }
            (Some(_), None) => {
                self.stop_session();
                self.begin_linger(now);
                self.forget_failure();
            }
            (None, Some(want)) => self.try_start(want, now),
            (None, None) => self.forget_failure(),
        }
    }

    fn apply_live(&mut self, want: Want, now: Hns) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let old = std::mem::replace(&mut session.spec, want.spec);
        let spec = session.spec.clone();
        let stats = session.video.stats();
        tracing::info!("session settings changed, applying them without restarting the video");
        let store = plan::store(&spec, &stats, &self.config.paths.buffer());
        if let Err(err) = self.ensure_buffer(store, plan::keep(&spec), true) {
            if self.held.is_none() {
                self.buffer_write_failed(&err.to_string(), now);
                return;
            }
            tracing::warn!("couldn't resize the replay buffer, keeping the old one: {err}");
        }
        if let Some(held) = self.held.as_mut() {
            held.game = want.game;
        }
        if old.audio == spec.audio {
            return;
        }
        let live = self
            .session
            .as_ref()
            .and_then(|session| session.audio.as_ref());
        match (
            plan::only_microphone_volume(old.audio.as_ref(), spec.audio.as_ref()),
            live,
        ) {
            (Some(volume), Some(audio)) => {
                tracing::info!("microphone volume set to {volume}");
                audio.set_microphone_volume(volume);
            }
            _ => self.restart_audio(now),
        }
    }

    fn restart_audio(&mut self, now: Hns) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        tracing::info!("audio settings changed, restarting audio");
        if let Some(audio) = session.audio.take() {
            audio.stop();
        }
        let old = std::mem::replace(&mut session.audio_rx, never());
        self.drain(&old);
        self.audio_failures = 0;
        problems::clear(&mut self.problems, ProblemKey::Audio);
        self.start_audio(now);
    }

    pub(super) fn forget_failure(&mut self) {
        self.failures = 0;
        self.failed_spec = None;
        self.retry_at = None;
        problems::clear(&mut self.problems, ProblemKey::Recording);
    }

    fn try_start(&mut self, want: Want, now: Hns) {
        if self.failed_spec.as_ref() == Some(&want.spec) {
            if self.retry_at.is_some_and(|retry| retry > now) {
                return;
            }
        } else {
            self.forget_failure();
        }
        self.starting = true;
        self.publish(now);
        self.starting = false;
        self.set_profile(true);

        let resume_at = self.resume_point(want.game.as_ref());
        let started_at = self.backends.clock.now();
        let zero = resume_at.map_or(started_at, |end| Hns(started_at.0 - end.0));
        let (video_tx, video_rx) = bounded(VIDEO_PACKET_QUEUE);
        let video =
            match self
                .backends
                .video
                .start(want.spec.video.clone(), zero, VIDEO_TRACK, video_tx)
            {
                Ok(video) => video,
                Err(err) => {
                    tracing::warn!("video start failed: {err}");
                    let delay = self.note_failure(&want.spec, now);
                    problems::set(
                        &mut self.problems,
                        problems::video_start_failed(&err, delay),
                    );
                    return;
                }
            };
        let stats = video.stats();
        let store = plan::store(&want.spec, &stats, &self.config.paths.buffer());
        if let Err(err) = self.ensure_buffer(store, plan::keep(&want.spec), resume_at.is_some()) {
            tracing::warn!("buffer setup failed: {err}");
            video.stop();
            let delay = self.note_failure(&want.spec, now);
            problems::set(
                &mut self.problems,
                problems::buffer_failed(&err.to_string(), delay),
            );
            return;
        }
        if let Some(held) = self.held.as_mut() {
            held.game.clone_from(&want.game);
        }
        self.linger_until = None;
        self.retry_at = None;
        problems::clear(&mut self.problems, ProblemKey::Recording);
        match encoder_problem(&self.config.settings.encoder, &stats) {
            Some(problem) => problems::set(&mut self.problems, problem),
            None => problems::clear(&mut self.problems, ProblemKey::Encoder),
        }
        let exit_watch = want
            .spec
            .pid
            .and_then(|pid| self.backends.platform.watch_exit(pid, self.exit_tx.clone()));
        tracing::info!(
            "recording {} with {} at {}x{}",
            want.game
                .as_ref()
                .map_or(save::DESKTOP, |game| game.name.as_str()),
            stats.encoder,
            stats.width,
            stats.height
        );
        self.session = Some(Session {
            spec: want.spec,
            zero,
            started: now,
            video,
            video_rx,
            audio: None,
            audio_rx: never(),
            audio_retry_at: None,
            _exit_watch: exit_watch,
        });
        self.audio_failures = 0;
        problems::clear(&mut self.problems, ProblemKey::Audio);
        self.start_audio(now);
    }

    fn note_failure(&mut self, spec: &SessionSpec, now: Hns) -> Duration {
        let wait = backoff(self.failures);
        self.failures += 1;
        self.failed_spec = Some(spec.clone());
        self.retry_at = Some(after(now, wait));
        wait
    }

    fn start_audio(&mut self, now: Hns) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.audio_retry_at = None;
        self.audio_layout = None;
        let Some(options) = session.spec.audio.clone() else {
            self.audio_layout = Some(Vec::new());
            self.settle_audio_layout();
            return;
        };
        let game_only = options.game_only;
        let (audio_tx, audio_rx) = unbounded();
        match self
            .backends
            .audio
            .start(options, session.zero, FIRST_AUDIO_TRACK, audio_tx)
        {
            Ok(audio) => {
                let fell_back = game_only && !audio.stats().game_only_active;
                session.audio = Some(audio);
                session.audio_rx = audio_rx;
                self.audio_layout = Some(Vec::new());
                problems::clear(&mut self.problems, ProblemKey::Audio);
                if fell_back {
                    problems::set(&mut self.problems, problems::game_sound_unavailable());
                }
            }
            Err(err) => {
                tracing::warn!("audio start failed: {err}");
                let wait = backoff(self.audio_failures);
                self.audio_failures += 1;
                session.audio_retry_at = Some(after(now, wait));
                problems::set(&mut self.problems, problems::audio_start_failed(&err, wait));
            }
        }
    }

    pub(super) fn retry_audio(&mut self, now: Hns) {
        let due = self
            .session
            .as_ref()
            .and_then(|session| session.audio_retry_at)
            .is_some_and(|retry| retry <= now);
        if due {
            self.start_audio(now);
        }
    }

    pub(super) fn audio_ended(&mut self, error: Option<&String>, now: Hns) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let Some(audio) = session.audio.take() else {
            return;
        };
        tracing::warn!("audio ended: {error:?}");
        audio.stop();
        let old = std::mem::replace(&mut session.audio_rx, never());
        self.drain(&old);
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let wait = backoff(self.audio_failures);
        self.audio_failures += 1;
        session.audio_retry_at = Some(after(now, wait));
        problems::set(
            &mut self.problems,
            problems::audio_failed(error.map(std::string::String::as_str), wait),
        );
        self.publish(now);
    }

    pub(super) fn video_ended(&mut self, error: Option<String>, now: Hns) {
        let Some(spec) = self.session.as_ref().map(|session| session.spec.clone()) else {
            return;
        };
        if self
            .game
            .as_ref()
            .is_some_and(|game| !self.backends.platform.window_open(game.window))
        {
            tracing::info!("game window closed");
            self.stop_session();
            self.begin_linger(now);
            self.forget_failure();
            self.detect(now);
            self.evaluate(now);
            self.sync_profile();
            self.publish(now);
            return;
        }
        tracing::warn!("video ended: {error:?}");
        self.stop_session();
        self.begin_linger(now);
        let wait = self.note_failure(&spec, now);
        if let Some(error) = error {
            problems::set(&mut self.problems, problems::video_stopped(&error, wait));
        }
        self.sync_profile();
        self.publish(now);
    }

    pub(super) fn buffer_write_failed(&mut self, error: &str, now: Hns) {
        let Some(spec) = self.session.as_ref().map(|session| session.spec.clone()) else {
            return;
        };
        tracing::warn!("buffer write failed: {error}");
        self.stop_session();
        self.retire_buffer();
        let wait = self.note_failure(&spec, now);
        problems::set(
            &mut self.problems,
            problems::buffer_write_failed(error, wait),
        );
        self.sync_profile();
        self.publish(now);
    }

    pub(super) fn stop_session(&mut self) {
        let Some(session) = self.session.take() else {
            return;
        };
        self.drain(&session.video_rx);
        session.video.stop();
        if let Some(audio) = session.audio {
            audio.stop();
        }
        self.drain(&session.video_rx);
        self.drain(&session.audio_rx);
        problems::clear(&mut self.problems, ProblemKey::Audio);
        problems::clear(&mut self.problems, ProblemKey::Encoder);
        self.forget_minimized();
    }
}

fn asked_codec(choice: CodecChoice) -> Option<VideoCodec> {
    match choice {
        CodecChoice::Auto => None,
        CodecChoice::H264 => Some(VideoCodec::H264),
        CodecChoice::Hevc => Some(VideoCodec::Hevc),
        CodecChoice::Av1 => Some(VideoCodec::Av1),
    }
}

fn encoder_problem(encoder: &Encoder, stats: &VideoStats) -> Option<Problem> {
    let on_cpu = !stats.hardware && encoder.device != EncodeDevice::Cpu;
    let swapped = asked_codec(encoder.codec)
        .zip(stats.codec)
        .filter(|(asked, used)| asked != used)
        .map(|(asked, used)| (codec_label(asked), codec_label(used)));
    match (on_cpu, swapped) {
        (true, Some((asked, used))) => Some(problems::encoder_and_codec_fallback(asked, used)),
        (true, None) => Some(problems::encoder_on_cpu()),
        (false, Some((asked, used))) => Some(problems::codec_fallback(asked, used, stats.hardware)),
        (false, None) => None,
    }
}
