mod buffer;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use bt_buffer::{Stats, Store};
use bt_core::clock::Hns;
use bt_core::ipc::{Event, RecorderState, Request};
use bt_core::media::MediaEvent;
use bt_core::perf::{
    BufferPerf, EncoderPerf, Linger, PerfEvent, PerfEventKind, RecorderPerf, push_event, unix_ms,
};
use bt_core::settings::Settings;
use bt_num::saturate;
use bt_recorder::{Backends, LiveVideo, Platform, VideoBackend};
use bt_video::{VideoOptions, VideoStats};
use crossbeam_channel::Sender;

use self::buffer::PerfBuffers;

pub const LEASE: Duration = Duration::from_secs(4);
pub const EVERY: Duration = Duration::from_secs(1);
const KEEP_KEYFRAMES: usize = 64;
const NO_TRACK: u32 = u32::MAX;

static PROBE: OnceLock<Probe> = OnceLock::new();

#[derive(Default)]
struct State {
    events: VecDeque<PerfEvent>,
    trims: u64,
    profile_switches: u64,
    sessions: u64,
    buffer: Option<BufferPerf>,
    next_buffer_id: u64,
    active_buffer: Option<u64>,
    encoder: Option<EncoderPerf>,
    keyframes: VecDeque<u64>,
    last_keyframe_pts: Option<i64>,
    keyframe_interval_ms: u32,
    linger: Option<Linger>,
    stopped_at: Option<u64>,
    recorder: Option<RecorderState>,
    game: Option<String>,
}

struct Shared {
    events: Mutex<Option<Sender<Event>>>,
    settings: PathBuf,
    lease: Mutex<Option<Instant>>,
    sampling: AtomicBool,
    watching: AtomicBool,
    pushed: AtomicU64,
    video_track: AtomicU32,
    state: Mutex<State>,
}

#[derive(Clone)]
pub struct Probe {
    shared: Arc<Shared>,
}

impl Probe {
    #[must_use]
    pub fn new(events: Sender<Event>, settings: PathBuf) -> Probe {
        Probe {
            shared: Arc::new(Shared {
                events: Mutex::new(Some(events)),
                settings,
                lease: Mutex::new(None),
                sampling: AtomicBool::new(false),
                watching: AtomicBool::new(false),
                pushed: AtomicU64::new(0),
                video_track: AtomicU32::new(NO_TRACK),
                state: Mutex::new(State::default()),
            }),
        }
    }

    #[must_use]
    pub fn install(self) -> Probe {
        PROBE.get_or_init(|| self).clone()
    }

    pub fn installed() -> Option<Probe> {
        PROBE.get().cloned()
    }

    pub fn release() {
        if let Some(probe) = PROBE.get() {
            probe.close();
        }
    }

    fn close(&self) {
        self.shared
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
    }

    fn send(&self, event: Event) -> bool {
        match &*self
            .shared
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            Some(events) => events.send(event).is_ok(),
            None => false,
        }
    }

    #[must_use]
    pub fn wrap(&self, backends: Backends) -> Backends {
        Backends {
            video: Box::new(PerfVideo {
                inner: backends.video,
                probe: self.clone(),
            }),
            buffer: Box::new(PerfBuffers {
                inner: backends.buffer,
                probe: self.clone(),
            }),
            platform: Box::new(PerfPlatform {
                inner: backends.platform,
                probe: self.clone(),
            }),
            ..backends
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn note(&self, event: PerfEvent) {
        push_event(&mut self.state().events, event);
    }

    fn watching(&self) -> bool {
        self.shared.watching.load(Ordering::Relaxed)
    }

    pub fn request(&self, request: &Request) {
        match request {
            Request::WatchPerf => self.watch(),
        }
    }

    pub fn watch(&self) {
        *self
            .shared
            .lease
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Instant::now() + LEASE);
        self.shared.watching.store(true, Ordering::Relaxed);
        if self.shared.sampling.swap(true, Ordering::AcqRel) {
            return;
        }
        let probe = self.clone();
        let started = std::thread::Builder::new()
            .name("perf".into())
            .stack_size(256 * 1024)
            .spawn(move || probe.sample_loop());
        if let Err(err) = started {
            tracing::warn!("perf sampler: {err}");
            self.shared.sampling.store(false, Ordering::Release);
            self.shared.watching.store(false, Ordering::Relaxed);
        }
    }

    fn lease_left(&self) -> bool {
        self.shared
            .lease
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some_and(|until| Instant::now() < until)
    }

    fn sample_loop(&self) {
        let memory = bt_video::VideoMemory::open();
        loop {
            let sample = self.sample(&memory);
            if !self.send(Event::Perf {
                perf: Box::new(sample),
            }) {
                break;
            }
            std::thread::sleep(EVERY);
            if !self.lease_left() {
                break;
            }
        }
        self.shared.watching.store(false, Ordering::Relaxed);
        self.shared.sampling.store(false, Ordering::Release);
        if self.lease_left() {
            self.watch();
        }
    }

    #[must_use]
    pub fn sample(&self, memory: &bt_video::VideoMemory) -> RecorderPerf {
        let process = bt_core::perf::current();
        let profile = bt_core::perf::profile();
        let adapters = memory.read();
        let state = self.state();
        let now = unix_ms();
        let buffer = state.buffer.clone().map(|mut buf| {
            buf.pushed_bytes = self.shared.pushed.load(Ordering::Relaxed);
            buf.keyframes_ms = state.keyframes.iter().copied().collect();
            buf
        });
        let encoder = state.encoder.clone().map(|mut enc| {
            enc.keyframe_interval_ms = state.keyframe_interval_ms;
            enc
        });
        RecorderPerf {
            at_ms: now,
            process,
            profile,
            adapters,
            buffer,
            encoder,
            linger: state.linger.filter(|linger| linger.until_ms > now),
            events: state.events.iter().cloned().collect(),
            trims: state.trims,
            profile_switches: state.profile_switches,
            sessions: state.sessions,
        }
    }

    pub fn observe(&self, event: &Event) {
        match event {
            Event::Status { status } => {
                let mut state = self.state();
                state.game = status.game.as_ref().map(|running| running.name.clone());
                let was = state.recorder.replace(status.state.clone());
                let kind = match (was, status.state.clone()) {
                    (Some(prev), RecorderState::Paused) if prev != RecorderState::Paused => {
                        Some(PerfEventKind::Paused)
                    }
                    (Some(RecorderState::Paused), next) if next != RecorderState::Paused => {
                        Some(PerfEventKind::Resumed)
                    }
                    _ => None,
                };
                if let Some(kind) = kind {
                    push_event(&mut state.events, PerfEvent::new(unix_ms(), kind));
                }
                match status.state {
                    RecorderState::Paused => {
                        state.stopped_at = None;
                        state.linger = None;
                    }
                    RecorderState::Idle => {
                        if let Some(started_ms) = state.stopped_at.take() {
                            let keep = self.keep_after_game();
                            let until_ms = started_ms + keep * 1000;
                            let now = unix_ms();
                            if keep > 0 && until_ms > now {
                                state.linger = Some(Linger {
                                    started_ms,
                                    until_ms,
                                });
                                let event = PerfEvent::new(now, PerfEventKind::LingerStart)
                                    .detail(format!("{keep} s"));
                                push_event(&mut state.events, event);
                            }
                        }
                    }
                    RecorderState::Starting | RecorderState::Recording | RecorderState::Error => {}
                }
            }
            Event::ClipSaved { seconds, .. } => self.note(
                PerfEvent::new(unix_ms(), PerfEventKind::Saved).detail(format!("{seconds:.0} s")),
            ),
            Event::ClipFailed { .. } => {
                self.note(PerfEvent::new(unix_ms(), PerfEventKind::SaveFailed));
            }
            _ => {}
        }
    }

    fn keep_after_game(&self) -> u64 {
        Settings::load(&self.shared.settings).map_or_else(
            |_| saturate::<u64, _>(Settings::default().buffer.keep_after_game_s),
            |settings| saturate::<u64, _>(settings.buffer.keep_after_game_s),
        )
    }

    fn buffer_opened(&self, store: &Store, keep: Hns) -> u64 {
        let label = match store {
            Store::Disk { .. } => "disk",
            Store::Memory { .. } => "memory",
        };
        let mut state = self.state();
        state.next_buffer_id += 1;
        let id = state.next_buffer_id;
        state.active_buffer = Some(id);
        state.buffer = Some(BufferPerf {
            store: label.to_string(),
            keep_seconds: keep.as_secs_f64(),
            bytes_reserved: store.max_bytes(),
            ..BufferPerf::default()
        });
        state.keyframes.clear();
        state.last_keyframe_pts = None;
        state.keyframe_interval_ms = 0;
        let event = PerfEvent::new(unix_ms(), PerfEventKind::BufferOpen).detail(label);
        push_event(&mut state.events, event);
        id
    }

    fn buffer_stats(&self, id: u64, snapshot: &Stats) {
        if !self.watching() {
            return;
        }
        let mut state = self.state();
        if state.active_buffer == Some(id)
            && let Some(buffer) = state.buffer.as_mut()
        {
            buffer.seconds = snapshot.seconds;
            buffer.bytes_used = snapshot.bytes_used;
            buffer.bytes_reserved = snapshot.bytes_reserved;
            buffer.packets = snapshot.packets;
            buffer.dropped_for_space = snapshot.dropped_for_space;
            buffer.writes_pending = saturate::<u64, _>(snapshot.writes_pending);
        }
    }

    fn buffer_pushed(&self, id: u64, bytes: u64, keyframe: Option<(u32, i64)>) {
        self.shared.pushed.fetch_add(bytes, Ordering::Relaxed);
        let Some((track, pts)) = keyframe else {
            return;
        };
        if track != self.shared.video_track.load(Ordering::Relaxed) {
            return;
        }
        let mut state = self.state();
        if state.active_buffer != Some(id) {
            return;
        }
        if let Some(last) = state.last_keyframe_pts
            && pts > last
        {
            state.keyframe_interval_ms = saturate::<u32, _>((pts.saturating_sub(last)) / 10_000);
        }
        state.last_keyframe_pts = Some(pts);
        while state.keyframes.len() >= KEEP_KEYFRAMES {
            state.keyframes.pop_front();
        }
        state.keyframes.push_back(unix_ms());
    }

    fn buffer_cleared(&self, id: u64) {
        let mut state = self.state();
        if state.active_buffer != Some(id) {
            return;
        }
        state.keyframes.clear();
        state.last_keyframe_pts = None;
        if let Some(buffer) = state.buffer.as_mut() {
            buffer.seconds = 0.0;
            buffer.bytes_used = 0;
            buffer.packets = 0;
        }
    }

    fn buffer_released(&self, id: u64) {
        let mut state = self.state();
        if state.active_buffer == Some(id) {
            state.active_buffer = None;
            state.buffer = None;
            state.linger = None;
            state.stopped_at = None;
            state.keyframes.clear();
        }
        push_event(
            &mut state.events,
            PerfEvent::new(unix_ms(), PerfEventKind::BufferRelease),
        );
    }

    fn session_started(&self, track_id: u32) {
        self.shared.video_track.store(track_id, Ordering::Relaxed);
        let mut state = self.state();
        state.sessions += 1;
        state.linger = None;
        state.stopped_at = None;
        state.last_keyframe_pts = None;
        state.keyframe_interval_ms = 0;
        let detail = state.game.clone().unwrap_or_default();
        push_event(
            &mut state.events,
            PerfEvent::new(unix_ms(), PerfEventKind::SessionStart).detail(detail),
        );
    }

    fn session_stats(&self, stats: &VideoStats) {
        if !self.watching() {
            return;
        }
        self.state().encoder = Some(EncoderPerf {
            name: stats.encoder.clone(),
            hardware: stats.hardware,
            codec: stats.codec.map(|codec| format!("{codec:?}").to_lowercase()),
            width: stats.width,
            height: stats.height,
            fps: stats.fps,
            bitrate: stats.bitrate,
            frames: stats.frames,
            repeated: stats.repeated,
            dropped: stats.dropped,
            keyframe_interval_ms: 0,
        });
    }

    fn session_stopped(&self) {
        self.shared.video_track.store(NO_TRACK, Ordering::Relaxed);
        let now = unix_ms();
        let mut state = self.state();
        state.encoder = None;
        state.stopped_at = state.active_buffer.map(|_| now);
        push_event(
            &mut state.events,
            PerfEvent::new(now, PerfEventKind::SessionStop),
        );
    }

    fn profile(&self, recording: bool) {
        let kind = if recording {
            PerfEventKind::RecordingProfile
        } else {
            PerfEventKind::IdleProfile
        };
        let mut state = self.state();
        state.profile_switches += 1;
        push_event(&mut state.events, PerfEvent::new(unix_ms(), kind));
    }

    fn trimmed(&self, before: u64, after: u64) {
        let mut state = self.state();
        state.trims += 1;
        push_event(
            &mut state.events,
            PerfEvent::new(unix_ms(), PerfEventKind::Trim).bytes(before, after),
        );
    }
}

pub fn request(request: &Request) {
    if let Some(probe) = Probe::installed() {
        probe.request(request);
    }
}

pub fn observe(event: &Event) {
    if let Some(probe) = PROBE.get() {
        probe.observe(event);
    }
}

struct PerfPlatform {
    inner: Box<dyn Platform>,
    probe: Probe,
}

impl Platform for PerfPlatform {
    fn idle_profile(&self) {
        self.inner.idle_profile();
        self.probe.profile(false);
    }

    fn recording_profile(&self) {
        self.inner.recording_profile();
        self.probe.profile(true);
    }

    fn trim_memory(&self) {
        let before = bt_core::perf::working_set();
        self.inner.trim_memory();
        self.probe.trimmed(before, bt_core::perf::working_set());
    }

    fn monitor_of_window(&self, window: isize) -> Option<isize> {
        self.inner.monitor_of_window(window)
    }

    fn window_open(&self, window: isize) -> bool {
        self.inner.window_open(window)
    }

    fn window_minimized(&self, window: isize) -> bool {
        self.inner.window_minimized(window)
    }

    fn restore_behind(&self, window: isize) -> bool {
        self.inner.restore_behind(window)
    }

    fn watch_exit(&self, pid: u32, exited: Sender<u32>) -> Option<Box<dyn Send>> {
        self.inner.watch_exit(pid, exited)
    }
}

struct PerfVideo {
    inner: Box<dyn VideoBackend>,
    probe: Probe,
}

impl VideoBackend for PerfVideo {
    fn start(
        &self,
        options: VideoOptions,
        zero: Hns,
        track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<Box<dyn LiveVideo>, String> {
        let inner = self.inner.start(options, zero, track_id, sink)?;
        self.probe.session_started(track_id);
        Ok(Box::new(PerfSession {
            inner,
            probe: self.probe.clone(),
        }))
    }
}

struct PerfSession {
    inner: Box<dyn LiveVideo>,
    probe: Probe,
}

impl LiveVideo for PerfSession {
    fn stats(&self) -> VideoStats {
        let stats = self.inner.stats();
        self.probe.session_stats(&stats);
        stats
    }

    fn request_keyframe(&self) {
        self.inner.request_keyframe();
    }

    fn stop(self: Box<Self>) {
        let PerfSession { inner, probe } = *self;
        inner.stop();
        probe.session_stopped();
    }
}
