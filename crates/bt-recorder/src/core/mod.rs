mod buffers;
mod live;
mod media;
mod minimized;
mod report;
mod saves;

use std::sync::Arc;
use std::time::Duration;

use bt_buffer::Store;
use bt_core::clock::Hns;
use bt_core::game::Game;
use bt_core::ipc::{Command, Event, Problem, Status};
use bt_core::media::{MediaEvent, Track};
use bt_num::saturate;
use crossbeam_channel::{Receiver, Sender, never, unbounded};
use parking_lot::Mutex;

use crate::RecorderConfig;
use crate::backend::{Backends, Buffer, Detect, LiveAudio, LiveVideo};
use crate::plan::SessionSpec;
use crate::problems;
use crate::save::SaveOutcome;
use crate::status::Publisher;

use minimized::Minimized;
pub(crate) use minimized::RESTORE_AFTER_SECS;
use saves::Saves;

pub(crate) const BACKOFF: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(30),
    Duration::from_secs(120),
];
pub(crate) const STABLE_AFTER: Duration = Duration::from_secs(60);
pub(crate) const SAVE_SETTLE: Duration = Duration::from_millis(400);
pub(crate) const RESUME_SETTLE: Duration = Duration::from_secs(3);
pub(crate) const MIN_PREVIOUS: f64 = 3.0;
pub(crate) const QUIT_SAVE_WAIT: Duration = Duration::from_secs(600);
pub(crate) const VIDEO_PACKET_QUEUE: usize = 1024;

struct Session {
    spec: SessionSpec,
    zero: Hns,
    started: Hns,
    video: Box<dyn LiveVideo>,
    video_rx: Receiver<MediaEvent>,
    audio: Option<Box<dyn LiveAudio>>,
    audio_rx: Receiver<MediaEvent>,
    audio_retry_at: Option<Hns>,
    _exit_watch: Option<Box<dyn Send>>,
}

struct Held {
    buffer: Box<dyn Buffer>,
    store: Store,
    keep: Hns,
    game: Option<Game>,
    video_scale: u32,
    end: Option<Hns>,
    tracks: Vec<Track>,
    parked: Option<Hns>,
    rejected: u64,
}

impl Held {
    fn new(buffer: Box<dyn Buffer>, store: Store, keep: Hns) -> Held {
        Held {
            buffer,
            store,
            keep,
            game: None,
            video_scale: 0,
            end: None,
            tracks: Vec::new(),
            parked: None,
            rejected: 0,
        }
    }

    fn clashes(&self, track: &Track) -> bool {
        self.tracks.iter().any(|existing| clash(existing, track))
    }

    fn has_footage(&self) -> bool {
        self.buffer.stats().packets > 0
    }
}

fn clash(held: &Track, new: &Track) -> bool {
    (held.id == new.id && held != new) || (held.is_video() && new.is_video() && held.id != new.id)
}

#[derive(Default)]
struct Handover {
    keep_apart: bool,
    restarting_video: bool,
}

pub(crate) struct Core {
    config: RecorderConfig,
    backends: Backends,
    events: Sender<Event>,
    shared: Arc<Mutex<Status>>,
    detector: Option<Box<dyn Detect>>,
    next_detect: Option<Hns>,
    games: Vec<Game>,
    game: Option<Game>,
    paused: bool,
    away: bool,
    wake_at: Option<Hns>,
    starting: bool,
    session: Option<Session>,
    held: Option<Held>,
    previous: Option<Held>,
    handover: Handover,
    audio_layout: Option<Vec<u32>>,
    retired: Vec<Box<dyn Buffer>>,
    linger_until: Option<Hns>,
    failures: u32,
    failed_spec: Option<SessionSpec>,
    retry_at: Option<Hns>,
    audio_failures: u32,
    saves: Saves,
    save_tx: Sender<SaveOutcome>,
    save_rx: Receiver<SaveOutcome>,
    exit_tx: Sender<u32>,
    exit_rx: Receiver<u32>,
    problems: Vec<Problem>,
    publisher: Publisher,
    recording_profile: Option<bool>,
    save_wait: Duration,
    minimized: Minimized,
}

fn after(now: Hns, wait: Duration) -> Hns {
    Hns(now.0 + saturate::<i64, _>(wait.as_nanos() / 100))
}

fn backoff(failures: u32) -> Duration {
    BACKOFF[saturate::<usize, _>(failures).min(BACKOFF.len() - 1)]
}

fn earliest(times: impl IntoIterator<Item = Option<Hns>>) -> Option<Hns> {
    times.into_iter().flatten().min()
}

impl Core {
    pub(crate) fn new(
        config: RecorderConfig,
        backends: Backends,
        events: Sender<Event>,
        shared: Arc<Mutex<Status>>,
    ) -> Core {
        let (save_tx, save_rx) = unbounded();
        let (exit_tx, exit_rx) = unbounded();
        Core {
            config,
            backends,
            events,
            shared,
            detector: None,
            next_detect: None,
            games: Vec::new(),
            game: None,
            paused: false,
            away: false,
            wake_at: None,
            starting: false,
            session: None,
            held: None,
            previous: None,
            handover: Handover::default(),
            audio_layout: None,
            retired: Vec::new(),
            linger_until: None,
            failures: 0,
            failed_spec: None,
            retry_at: None,
            audio_failures: 0,
            saves: Saves::default(),
            save_tx,
            save_rx,
            exit_tx,
            exit_rx,
            problems: Vec::new(),
            publisher: Publisher::default(),
            recording_profile: None,
            save_wait: QUIT_SAVE_WAIT,
            minimized: Minimized::default(),
        }
    }

    pub(crate) fn now(&self) -> Hns {
        self.backends.clock.now()
    }

    pub(crate) fn startup(&mut self) {
        let now = self.now();
        let repaired = bt_core::limits::repair_recording(&mut self.config.settings);
        if !repaired.is_empty() {
            tracing::warn!("settings out of range at startup: {}", repaired.join(", "));
            problems::set(&mut self.problems, problems::settings_repaired(&repaired));
        }
        self.sync_detector(now);
        self.detect(now);
        self.evaluate(now);
        self.sync_profile();
        self.publish(now);
    }

    pub(crate) fn video_events(&self) -> Receiver<MediaEvent> {
        self.session
            .as_ref()
            .map_or_else(never, |session| session.video_rx.clone())
    }

    pub(crate) fn audio_events(&self) -> Receiver<MediaEvent> {
        self.session
            .as_ref()
            .map_or_else(never, |session| session.audio_rx.clone())
    }

    pub(crate) fn save_results(&self) -> Receiver<SaveOutcome> {
        self.save_rx.clone()
    }

    pub(crate) fn process_exits(&self) -> Receiver<u32> {
        self.exit_rx.clone()
    }

    pub(crate) fn deadline(&self) -> Option<Hns> {
        let session = self.session.as_ref();
        let live_status = session.and(self.publisher.next_live_at());
        let audio_retry = session.and_then(|live| live.audio_retry_at);
        let stable = session
            .filter(|_| self.failures > 0 || self.audio_failures > 0)
            .map(|live| after(live.started, STABLE_AFTER));
        let retry = if session.is_none() {
            self.retry_at
        } else {
            None
        };
        let linger = if session.is_none() && !self.saves.busy() && !self.paused && !self.away {
            self.linger_until
        } else {
            None
        };
        let settle = self.saves.waiting.front().map(|(_, due)| *due);
        let window = f64::from(self.config.settings.buffer.seconds);
        let release = self
            .previous
            .as_ref()
            .and_then(|prev| prev.parked)
            .map(|parked| {
                after(
                    parked,
                    Duration::from_secs_f64((window - MIN_PREVIOUS).max(0.0)),
                )
            });
        earliest([
            release,
            self.next_detect,
            live_status,
            audio_retry,
            stable,
            retry,
            linger,
            settle,
            self.wake_at,
            self.minimized_check_at(),
        ])
    }

    pub(crate) fn command(&mut self, command: &Command) {
        let now = self.now();
        match command {
            Command::SaveClip { seconds } => self.request_save(*seconds, now),
            Command::Pause => {
                self.paused = true;
                self.evaluate(now);
            }
            Command::Resume => {
                self.paused = false;
                self.away = false;
                self.wake_at = None;
                self.evaluate(now);
            }
            Command::ReloadSettings => self.reload_settings(now),
            Command::ListCandidates => self.list_candidates(now),
            Command::OpenLibrary
            | Command::OpenEditor { .. }
            | Command::OpenSettings
            | Command::Quit
            | Command::CheckForUpdates
            | Command::ApplyUpdate
            | Command::SkipUpdate { .. } => {
                tracing::debug!("recorder ignores {command:?}");
            }
        }
        self.sync_profile();
        self.publish(now);
    }

    pub(crate) fn suspend(&mut self) {
        let now = self.now();
        tracing::info!("the system is going to sleep or switching away, pausing");
        self.away = true;
        self.wake_at = None;
        self.settled_saves(Hns(i64::MAX));
        self.evaluate(now);
        self.sync_profile();
        self.publish(now);
    }

    pub(crate) fn wake(&mut self) {
        let now = self.now();
        if self.away {
            if self.wake_at.is_none() {
                tracing::info!(
                    "the system is back, resuming in {} s",
                    RESUME_SETTLE.as_secs()
                );
                self.wake_at = Some(after(now, RESUME_SETTLE));
            }
        } else if self.session.is_none() {
            self.forget_failure();
            self.detect(now);
            self.evaluate(now);
        }
        self.sync_profile();
        self.publish(now);
    }

    fn woke(&mut self, now: Hns) {
        if self.wake_at.is_none_or(|wake| wake > now) {
            return;
        }
        tracing::info!("resuming after sleep or a session switch");
        self.away = false;
        self.wake_at = None;
        self.forget_failure();
        self.detect(now);
        if self.linger_until.is_some() {
            let keep =
                Duration::from_secs(u64::from(self.config.settings.buffer.keep_after_game_s));
            self.linger_until = Some(after(now, keep));
        }
    }

    pub(crate) fn foreground_changed(&mut self) {
        let now = self.now();
        self.detect(now);
        self.evaluate(now);
        self.sync_profile();
        self.publish(now);
    }

    pub(crate) fn process_exited(&mut self, pid: u32) {
        tracing::info!("process {pid} exited");
        self.foreground_changed();
    }

    pub(crate) fn run_due(&mut self) {
        let now = self.now();
        if self.deadline().is_none_or(|due| due > now) {
            return;
        }
        self.settled_saves(now);
        self.woke(now);
        if self.next_detect.is_some_and(|next| next <= now) {
            self.detect(now);
        }
        if let Some(session) = &self.session
            && after(session.started, STABLE_AFTER) <= now
        {
            self.failures = 0;
            self.audio_failures = 0;
        }
        self.retry_audio(now);
        self.expire_linger(now);
        self.evaluate(now);
        self.trim_previous(now);
        self.check_minimized(now);
        self.sync_profile();
        self.publish(now);
    }

    pub(crate) fn shutdown(&mut self) {
        let now = self.now();
        self.settled_saves(Hns(i64::MAX));
        self.stop_session();
        while self.saves.busy() {
            match self.save_rx.recv_timeout(self.save_wait) {
                Ok(outcome) => self.save_done(outcome),
                Err(err) => {
                    tracing::warn!("stopped waiting for a save to finish: {err}");
                    break;
                }
            }
        }
        self.drop_buffer();
        self.detector = None;
        self.retired.clear();
        self.sync_profile();
        tracing::info!("recorder stopped at {:.1} s", now.as_secs_f64());
    }
}
