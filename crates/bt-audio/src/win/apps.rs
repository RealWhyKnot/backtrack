use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bt_core::clock::{Hns, now};
use bt_num::saturate;
use parking_lot::Mutex;

use super::wasapi::{Endpoint, WasapiSource};
use crate::AudioOptions;
use crate::apps::{on_default, overlaps, roots};
use crate::engine::{SourceFactory, StopSignal};
use crate::lane::{BLOCK_FRAMES, Doorbell, Lane};
use crate::source::{Capture, Poll, Source, SourceKind};
use crate::timeline::{Conditioner, OUTPUT_RATE, index_at};

const WATCH_EVERY_MS: u32 = 200;
const UNMUTE_AFTER: Duration = Duration::from_millis(600);
const BEHIND: i64 = 3_000_000;
const RETRY_AFTER: Duration = Duration::from_secs(2);

type LaneSnapshot = Arc<[(Arc<Lane>, Arc<AtomicBool>)]>;
type Lanes = Arc<Mutex<LaneSnapshot>>;

struct Worker {
    pid: u32,
    process: bt_core::win::OwnedHandle,
    lane: Arc<Lane>,
    muted: Arc<AtomicBool>,
    quiet_since: Option<Instant>,
    fresh: bool,
    stop: Arc<StopSignal>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn worker(pid: u32, zero: Hns) -> Result<Worker, String> {
    let process = bt_core::win::open_process(pid)
        .map_err(|err| format!("Couldn't open app {pid} to record its sound: {err}"))?;
    let stop = Arc::new(StopSignal::new()?);
    let (bell, _wake) = Doorbell::new();
    let lane = Arc::new(Lane::new(index_at(zero, now()), bell));
    let worker_stop = Arc::clone(&stop);
    let worker_lane = Arc::clone(&lane);
    let thread = std::thread::Builder::new()
        .name(format!("bt-app-audio-{pid}"))
        .spawn(move || {
            let mut conditioner = Conditioner::new(zero, Arc::clone(&worker_lane));
            match WasapiSource::open(Endpoint::Process(pid), worker_stop) {
                Ok(mut source) => loop {
                    match source.poll() {
                        Poll::Data(data) => conditioner.push(&data),
                        Poll::Idle { now } => conditioner.idle(now),
                        Poll::Stopped => break,
                    }
                },
                Err(error) => tracing::debug!(pid, "App audio unavailable: {error}"),
            }
            worker_lane.close();
        })
        .map_err(|err| format!("Couldn't start app audio: {err}"))?;
    Ok(Worker {
        pid,
        process,
        lane,
        muted: Arc::new(AtomicBool::new(true)),
        quiet_since: None,
        fresh: true,
        stop,
        thread: Some(thread),
    })
}

fn fail(failed: &mut Vec<(u32, Instant)>, pid: u32, at: Instant) -> bool {
    if let Some(entry) = failed.iter_mut().find(|(failed_pid, _)| *failed_pid == pid) {
        entry.1 = at;
        false
    } else {
        failed.push((pid, at));
        true
    }
}

fn watch(
    options: &AudioOptions,
    system_active: &AtomicBool,
    stop: &StopSignal,
    shared: &Lanes,
    zero: Hns,
) {
    let _com = bt_core::win::Apartment::mta();
    let mut workers: Vec<Worker> = Vec::new();
    let mut failed: Vec<(u32, Instant)> = Vec::new();
    let names = bt_core::settings::normalize_extra_apps(&options.extra_apps).unwrap_or_default();
    while !stop.is_set() {
        let system = system_active.load(Ordering::Acquire);
        let game = options.game_pid.filter(|_| options.game_only && !system);
        let processes = super::sessions::processes().unwrap_or_default();
        let sessions = if system {
            super::sessions::sessions().ok()
        } else {
            Some(Vec::new())
        };
        let wanted: Vec<u32> = roots(&names, &processes)
            .into_iter()
            .filter(|pid| !game.is_some_and(|game| overlaps(*pid, game, &processes)))
            .collect();
        let checked = Instant::now();
        failed.retain(|(pid, _)| wanted.contains(pid));
        for worker in &workers {
            if worker.lane.is_closed() && !worker.process.signaled() {
                fail(&mut failed, worker.pid, checked);
            }
        }
        let previous_count = workers.len();
        workers.retain(|worker| {
            wanted.contains(&worker.pid) && !worker.lane.is_closed() && !worker.process.signaled()
        });
        let mut lanes_changed = workers.len() != previous_count;
        for pid in wanted {
            let waiting = failed.iter().any(|(failed_pid, at)| {
                *failed_pid == pid && checked.duration_since(*at) < RETRY_AFTER
            });
            if waiting || workers.iter().any(|worker| worker.pid == pid) {
                continue;
            }
            match worker(pid, zero) {
                Ok(worker) => {
                    workers.push(worker);
                    lanes_changed = true;
                }
                Err(error) => {
                    if fail(&mut failed, pid, checked) {
                        tracing::warn!("{error}");
                    }
                }
            }
        }
        for worker in &mut workers {
            let Some(sessions) = sessions.as_ref() else {
                continue;
            };
            if on_default(worker.pid, &processes, sessions) {
                worker.quiet_since = None;
                worker.muted.store(true, Ordering::Release);
            } else {
                let since = *worker.quiet_since.get_or_insert(checked);
                if worker.fresh || !system || checked.duration_since(since) >= UNMUTE_AFTER {
                    worker.muted.store(false, Ordering::Release);
                }
            }
            worker.fresh = false;
        }
        if lanes_changed {
            let lanes = workers
                .iter()
                .map(|worker| (Arc::clone(&worker.lane), Arc::clone(&worker.muted)))
                .collect();
            *shared.lock() = lanes;
        }
        let _ = bt_core::win::wait_any(&[stop.event().raw()], WATCH_EVERY_MS);
    }
}

pub(crate) fn source_factory(
    options: AudioOptions,
    system_active: Arc<AtomicBool>,
) -> SourceFactory {
    Box::new(move |stop| {
        let zero = now();
        let lanes: Lanes = Arc::new(Mutex::new(Arc::from([])));
        let shared = Arc::clone(&lanes);
        let manager_stop = Arc::clone(&stop);
        let manager = std::thread::Builder::new()
            .name("bt-app-audio-watch".into())
            .spawn(move || watch(&options, &system_active, &manager_stop, &shared, zero))
            .map_err(|err| format!("Couldn't watch app audio: {err}"))?;
        Ok(Box::new(AppsSource {
            stop,
            lanes,
            manager: Some(manager),
            zero,
            position: 0,
            mixed: vec![0.0; BLOCK_FRAMES * 2],
            scratch: vec![0.0; BLOCK_FRAMES * 2],
            next: Instant::now(),
        }))
    })
}

struct AppsSource {
    stop: Arc<StopSignal>,
    lanes: Lanes,
    manager: Option<JoinHandle<()>>,
    zero: Hns,
    position: i64,
    mixed: Vec<f32>,
    scratch: Vec<f32>,
    next: Instant,
}

impl Source for AppsSource {
    fn kind(&self) -> SourceKind {
        SourceKind::ExtraApps
    }

    fn poll(&mut self) -> Poll<'_> {
        if self.stop.is_set() {
            return Poll::Stopped;
        }
        let remaining = self.next.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            let _ = bt_core::win::wait_any(
                &[self.stop.event().raw()],
                saturate(remaining.as_millis().max(1)),
            );
        }
        if self.stop.is_set() {
            return Poll::Stopped;
        }
        let arrival = now();
        let ready = index_at(self.zero, Hns(arrival.0 - BEHIND));
        if ready - self.position < saturate::<i64, _>(BLOCK_FRAMES) {
            self.next = Instant::now() + Duration::from_millis(10);
            return Poll::Idle {
                now: Hns(arrival.0 - BEHIND),
            };
        }
        self.mixed.fill(0.0);
        let lanes = Arc::clone(&self.lanes.lock());
        for (lane, muted) in lanes.iter() {
            lane.read_block(self.position, &mut self.scratch);
            if !muted.load(Ordering::Acquire) {
                crate::dsp::mix::mix_into(&mut self.mixed, &self.scratch, 1.0);
            }
        }
        let time = Hns(self.zero.0 + self.position * Hns::PER_SECOND / i64::from(OUTPUT_RATE));
        self.position += saturate::<i64, _>(BLOCK_FRAMES);
        self.next = Instant::now();
        Poll::Data(Capture {
            time,
            arrival,
            rate: OUTPUT_RATE,
            stereo: &self.mixed,
            discontinuity: false,
        })
    }
}

impl Drop for AppsSource {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(manager) = self.manager.take() {
            let _ = manager.join();
        }
    }
}
