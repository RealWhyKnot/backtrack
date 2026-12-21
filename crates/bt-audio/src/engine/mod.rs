use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bt_core::clock::Hns;
use bt_core::media::{MediaEvent, Packet, StreamKind, Track};
use bt_num::saturate;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;

use crate::AudioStats;
use crate::dsp::mix::{mix_into, to_pcm16};
use crate::encoder::AacEncode;
use crate::lane::{BLOCK_FRAMES, Doorbell, Lane};
use crate::layout::{TrackPlan, plan_tracks};
use crate::source::{Poll, Source, SourceKind};
use crate::timeline::{Conditioner, OUTPUT_RATE};

const START_LIMIT: Duration = Duration::from_secs(20);
const ABANDON_GRACE: Duration = Duration::from_millis(100);
const ABANDON_POLL: Duration = Duration::from_millis(5);

pub(crate) struct StopSignal {
    flag: AtomicBool,
    #[cfg(windows)]
    event: bt_core::win::Event,
}

impl StopSignal {
    pub(crate) fn new() -> Result<StopSignal, String> {
        Ok(StopSignal {
            flag: AtomicBool::new(false),
            #[cfg(windows)]
            event: bt_core::win::Event::manual()
                .map_err(|error| format!("Couldn't create an event: {error}"))?,
        })
    }

    pub(crate) fn set(&self) {
        self.flag.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        self.event.set();
    }

    pub(crate) fn is_set(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    #[cfg(windows)]
    pub(crate) fn event(&self) -> &bt_core::win::Event {
        &self.event
    }
}

pub(crate) type SourceFactory =
    Box<dyn FnOnce(Arc<StopSignal>) -> Result<Box<dyn Source>, String> + Send>;
pub(crate) type EncoderFactory = Box<dyn Fn() -> Result<Box<dyn AacEncode>, String> + Send>;

pub(crate) struct EngineSetup {
    pub zero: Hns,
    pub origin: i64,
    pub first_track_id: u32,
    pub separate_tracks: bool,
    pub microphone_gain: f32,
}

struct Shared {
    lanes: Vec<Arc<Lane>>,
    tracks: AtomicU32,
    game_only_active: AtomicBool,
    microphone_gain: AtomicU32,
}

pub(crate) struct Engine {
    stop: Arc<StopSignal>,
    shared: Arc<Shared>,
    doorbell: Doorbell,
    captures: Vec<JoinHandle<()>>,
    mixer: Option<JoinHandle<()>>,
}

impl Engine {
    pub(crate) fn start(
        setup: &EngineSetup,
        sources: Vec<SourceFactory>,
        encoder: EncoderFactory,
        sink: Sender<MediaEvent>,
    ) -> Result<Engine, String> {
        let stop = Arc::new(StopSignal::new()?);
        let (doorbell, wake) = Doorbell::new();
        let lanes: Vec<Arc<Lane>> = sources
            .iter()
            .map(|_| Arc::new(Lane::new(setup.origin, doorbell.clone())))
            .collect();
        let shared = Arc::new(Shared {
            lanes,
            tracks: AtomicU32::new(0),
            game_only_active: AtomicBool::new(false),
            microphone_gain: AtomicU32::new(setup.microphone_gain.to_bits()),
        });
        let mut engine = Engine {
            stop: Arc::clone(&stop),
            shared: Arc::clone(&shared),
            doorbell,
            captures: Vec::new(),
            mixer: None,
        };

        let mut opened = Vec::new();
        for (index, factory) in sources.into_iter().enumerate() {
            let (report, result) = crossbeam_channel::bounded(1);
            let lane = Arc::clone(&shared.lanes[index]);
            let stop = Arc::clone(&stop);
            let zero = setup.zero;
            let handle = std::thread::Builder::new()
                .name(format!("bt-audio-capture-{index}"))
                .spawn(move || capture_thread(factory, stop, zero, lane, report))
                .map_err(|error| format!("Couldn't start audio capture: {error}"))?;
            engine.captures.push(handle);
            opened.push(result);
        }
        let mut kinds = Vec::new();
        for result in opened {
            kinds.push(engine.ready(&result, "Audio capture stopped while starting.")?);
        }
        shared
            .game_only_active
            .store(kinds.contains(&SourceKind::Game), Ordering::Relaxed);
        let plans = plan_tracks(&kinds, setup.separate_tracks, setup.first_track_id);
        if plans.is_empty() {
            return Ok(engine);
        }
        let inputs = mixer_inputs(&plans, &kinds);
        let (report, result) = crossbeam_channel::bounded(1);
        let mixer = Mixer {
            shared: Arc::clone(&shared),
            stop,
            wake,
            sink,
            position: setup.origin,
            plans,
            inputs,
        };
        let handle = std::thread::Builder::new()
            .name("bt-audio-mix".into())
            .spawn(move || mixer.run(&encoder, report))
            .map_err(|error| format!("Couldn't start the audio encoder: {error}"))?;
        engine.mixer = Some(handle);
        let count = engine.ready(&result, "The audio encoder stopped while starting.")?;
        shared.tracks.store(count, Ordering::Relaxed);
        Ok(engine)
    }

    fn ready<Output>(
        &mut self,
        result: &Receiver<Result<Output, String>>,
        stopped: &str,
    ) -> Result<Output, String> {
        self.await_ready(result, stopped, START_LIMIT)
    }

    fn await_ready<Output>(
        &mut self,
        result: &Receiver<Result<Output, String>>,
        stopped: &str,
        limit: Duration,
    ) -> Result<Output, String> {
        match result.recv_timeout(limit) {
            Ok(outcome) => {
                if outcome.is_err() {
                    self.shutdown();
                }
                outcome
            }
            Err(RecvTimeoutError::Timeout) => {
                self.abandon();
                Err("Audio didn't respond.".to_string())
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.shutdown();
                Err(stopped.to_string())
            }
        }
    }

    pub(crate) fn stats(&self) -> AudioStats {
        let silence: u64 = self
            .shared
            .lanes
            .iter()
            .map(|lane| lane.silence_frames())
            .sum();
        AudioStats {
            tracks: self.shared.tracks.load(Ordering::Relaxed),
            silence_filled_ms: silence * 1000 / u64::from(OUTPUT_RATE),
            game_only_active: self.shared.game_only_active.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn set_microphone_gain(&self, gain: f32) {
        self.shared
            .microphone_gain
            .store(gain.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.set();
        for handle in self.captures.drain(..) {
            let _ = handle.join();
        }
        self.doorbell.ring();
        if let Some(handle) = self.mixer.take() {
            let _ = handle.join();
        }
    }

    fn abandon(&mut self) {
        self.stop.set();
        self.doorbell.ring();
        let mut pending = std::mem::take(&mut self.captures);
        if let Some(handle) = self.mixer.take() {
            pending.push(handle);
        }
        if pending.is_empty() {
            return;
        }
        let deadline = Instant::now() + ABANDON_GRACE;
        loop {
            for thread in take_finished(&mut pending) {
                reap(thread);
            }
            if pending.is_empty() || Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(ABANDON_POLL);
        }
        if !pending.is_empty() {
            tracing::warn!(
                "{} audio thread(s) didn't stop in time; leaving them parked",
                pending.len()
            );
            TIMED_OUT.park(pending);
        }
    }
}

struct Parked(Mutex<Vec<JoinHandle<()>>>);

impl Parked {
    const fn new() -> Parked {
        Parked(Mutex::new(Vec::new()))
    }

    fn park(&self, threads: Vec<JoinHandle<()>>) {
        let finished = {
            let mut guard = self.0.lock();
            let finished = take_finished(&mut guard);
            guard.extend(threads);
            finished
        };
        for thread in finished {
            reap(thread);
        }
    }
}

fn take_finished(threads: &mut Vec<JoinHandle<()>>) -> Vec<JoinHandle<()>> {
    let mut finished = Vec::new();
    let mut index = 0;
    while index < threads.len() {
        if threads[index].is_finished() {
            finished.push(threads.swap_remove(index));
        } else {
            index += 1;
        }
    }
    finished
}

fn reap(thread: JoinHandle<()>) {
    if thread.join().is_err() {
        tracing::warn!("a timed-out audio thread panicked");
    }
}

static TIMED_OUT: Parked = Parked::new();

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn mixer_inputs(plans: &[TrackPlan], kinds: &[SourceKind]) -> Vec<Vec<(usize, bool)>> {
    plans
        .iter()
        .map(|plan| {
            plan.inputs
                .iter()
                .map(|kind| {
                    let lane = kinds.iter().position(|entry| entry == kind).unwrap_or(0);
                    (lane, *kind == SourceKind::Microphone)
                })
                .collect()
        })
        .collect()
}

fn capture_thread(
    factory: SourceFactory,
    stop: Arc<StopSignal>,
    zero: Hns,
    lane: Arc<Lane>,
    report: Sender<Result<SourceKind, String>>,
) {
    let _closer = CloseOnExit {
        lane: Arc::clone(&lane),
        stop: Arc::clone(&stop),
    };
    #[cfg(windows)]
    bt_core::win::thread_full_speed();
    let mut source = match factory(stop) {
        Ok(source) => source,
        Err(error) => {
            let _ = report.send(Err(error));
            return;
        }
    };
    let _ = report.send(Ok(source.kind()));
    drop(report);
    let mut conditioner = Conditioner::new(zero, lane);
    loop {
        match source.poll() {
            Poll::Data(capture) => conditioner.push(&capture),
            Poll::Idle { now } => conditioner.idle(now),
            Poll::Stopped => break,
        }
    }
}

struct CloseOnExit {
    lane: Arc<Lane>,
    stop: Arc<StopSignal>,
}

impl Drop for CloseOnExit {
    fn drop(&mut self) {
        if !self.stop.is_set() {
            tracing::warn!("an audio capture ended before the recording stopped");
        }
        self.lane.close();
    }
}

struct Mixer {
    shared: Arc<Shared>,
    stop: Arc<StopSignal>,
    wake: Receiver<()>,
    sink: Sender<MediaEvent>,
    position: i64,
    plans: Vec<TrackPlan>,
    inputs: Vec<Vec<(usize, bool)>>,
}

impl Mixer {
    fn run(mut self, factory: &EncoderFactory, report: Sender<Result<u32, String>>) {
        #[cfg(windows)]
        bt_core::win::thread_full_speed();
        let mut encoders = Vec::with_capacity(self.plans.len());
        for _ in &self.plans {
            match factory() {
                Ok(encoder) => encoders.push(encoder),
                Err(error) => {
                    let _ = report.send(Err(error));
                    return;
                }
            }
        }
        for (plan, encoder) in self.plans.iter().zip(&encoders) {
            let track = Track {
                id: plan.id,
                role: plan.role,
                kind: StreamKind::Audio(encoder.config()),
            };
            let _ = self.sink.send(MediaEvent::Track(track));
        }
        let _ = report.send(Ok(saturate::<u32, _>(self.plans.len())));
        drop(report);
        let error = self.mix_until_stopped(&mut encoders);
        let dropped: u64 = self
            .shared
            .lanes
            .iter()
            .map(|lane| lane.dropped_frames())
            .sum();
        if dropped > 0 {
            tracing::warn!("audio mixer fell behind and dropped {dropped} frames");
        }
        for (plan, encoder) in self.plans.iter().zip(encoders.iter_mut()) {
            let mut finish_error = None;
            if error.is_none() {
                let sink = &self.sink;
                let id = plan.id;
                if let Err(err) = encoder.finish(&mut |frame| send_frame(sink, id, &frame)) {
                    finish_error = Some(err);
                }
            }
            let _ = self.sink.send(MediaEvent::Ended {
                track: plan.id,
                error: error.clone().or(finish_error),
            });
        }
    }

    fn mix_until_stopped(&mut self, encoders: &mut [Box<dyn AacEncode>]) -> Option<String> {
        let lanes = self.shared.lanes.clone();
        let mut lane_blocks = vec![vec![0.0f32; BLOCK_FRAMES * 2]; lanes.len()];
        let mut mixed = vec![0.0f32; BLOCK_FRAMES * 2];
        let mut pcm = vec![0i16; BLOCK_FRAMES * 2];
        loop {
            let woke = self.wake.recv().is_ok();
            let stopping = !woke || self.stop.is_set();
            loop {
                let ready = lanes
                    .iter()
                    .filter(|lane| !lane.is_closed())
                    .map(|lane| lane.end())
                    .min()
                    .or_else(|| lanes.iter().map(|lane| lane.end()).max())
                    .unwrap_or(self.position);
                if ready - self.position < saturate::<i64, _>(BLOCK_FRAMES) {
                    break;
                }
                for (lane, block) in lanes.iter().zip(lane_blocks.iter_mut()) {
                    lane.read_block(self.position, block);
                }
                for ((plan, inputs), encoder) in
                    self.plans.iter().zip(&self.inputs).zip(encoders.iter_mut())
                {
                    mixed.fill(0.0);
                    let microphone_gain =
                        f32::from_bits(self.shared.microphone_gain.load(Ordering::Relaxed));
                    for (lane, microphone) in inputs {
                        let gain = if *microphone { microphone_gain } else { 1.0 };
                        mix_into(&mut mixed, &lane_blocks[*lane], gain);
                    }
                    to_pcm16(&mixed, &mut pcm);
                    let sink = &self.sink;
                    let id = plan.id;
                    if let Err(error) = encoder.encode(&pcm, self.position, &mut |frame| {
                        send_frame(sink, id, &frame);
                    }) {
                        self.stop.set();
                        return Some(error);
                    }
                }
                self.position += saturate::<i64, _>(BLOCK_FRAMES);
            }
            if stopping {
                return None;
            }
        }
    }
}

fn send_frame(sink: &Sender<MediaEvent>, track: u32, frame: &crate::encoder::AacFrame<'_>) {
    let packet = Packet {
        track,
        pts: frame.pts,
        dts: frame.pts,
        duration: frame.duration,
        keyframe: true,
        data: Arc::from(frame.data),
    };
    let _ = sink.send(MediaEvent::Packet(packet));
}
