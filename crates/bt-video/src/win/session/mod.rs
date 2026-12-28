mod parked;
mod tick;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use bt_core::clock::{self, Hns};
use bt_core::media::{MediaEvent, VideoCodec};
use bt_num::saturate;
use crossbeam_channel::{RecvTimeoutError, Sender, TrySendError};
use parking_lot::Mutex;
use windows::Win32::Media::MediaFoundation::IMFSample;

use crate::choice::{GpuInventory, Step, cpu_label, hardware_label, plan, vendor_label};
use crate::hdr::select_capture_format;
use crate::pacing::{KeyframeGrid, Pacer};
use crate::packetize::Packetizer;
use crate::win::WinGpus;
use crate::win::capture::{self, Capture, item_size};
use crate::win::convert::Converter;
use crate::win::cpu::{CpuPath, SoftwareEncoder, WORKER_THREADS};
use crate::win::device::Gpu;
use crate::win::dxgi::DxgiAdapter;
use crate::win::hardware::{BACKLOG, GpuEncoder, HardwareEncoder};
use crate::win::mft::hardware_encoders;
use crate::win::pool::SamplePool;
use crate::win::sys::{Apartment, Event, MediaFoundation, MmcssTask, TickTimer};
use crate::win::tonemap::ToneMapper;
use crate::win::transform::EncoderSetup;
use crate::{VideoOptions, VideoStats};

use parked::Parked;
use tick::{finish, tick_loop};

const GPU_SURFACES: u32 = 4;
fn gpu_surfaces_most() -> u32 {
    saturate::<u32, _>(BACKLOG) + 3
}
const DRAIN_LIMIT: Duration = Duration::from_secs(2);
const ENCODER_GOP_SLACK: u32 = 8;
const START_LIMIT: Duration = Duration::from_secs(20);
const ENDED_RETRY: Duration = Duration::from_millis(10);

pub(super) const NOT_SUPPORTED: &str = "Screen capture isn't available on this version of Windows.";
pub(super) const CANNOT_CAPTURE: &str = "This window or screen can't be captured.";
pub(super) const NO_ENCODER: &str = "No video encoder could be started.";
pub(super) const WINDOW_CLOSED: &str = "The captured window was closed.";
pub(super) const SCREEN_GONE: &str = "The captured screen was disconnected.";
pub(super) const DEVICE_LOST: &str = "The graphics card was reset or removed.";
pub(super) const ENCODER_FAILED: &str = "The video encoder stopped with an error.";
pub(super) const START_TIMED_OUT: &str = "The screen capture or video encoder didn't respond.";
pub(super) const STILL_STUCK: &str =
    "The last screen capture is still stuck, so a new one can't start yet.";

struct Shared {
    stop: Event,
    keyframe: AtomicBool,
    abandoned: AtomicBool,
    stopping: AtomicBool,
    stats: Mutex<VideoStats>,
}

pub(crate) struct Session {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Session {
    pub(crate) fn start(
        options: VideoOptions,
        zero: Hns,
        track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<Session, String> {
        if !TIMED_OUT.is_clear() {
            tracing::warn!("the last timed-out video start is still stuck; not starting another");
            return Err(STILL_STUCK.to_string());
        }
        let shared = Arc::new(Shared {
            stop: Event::auto().map_err(|error| format!("Couldn't create an event: {error}"))?,
            keyframe: AtomicBool::new(false),
            abandoned: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            stats: Mutex::new(VideoStats::default()),
        });
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<(), String>>(1);
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("bt-video".into())
            .spawn(move || run(&options, zero, track_id, &sink, &thread_shared, &ready_tx))
            .map_err(|error| format!("Couldn't start the video thread: {error}"))?;
        match ready_rx.recv_timeout(START_LIMIT) {
            Ok(Ok(())) => Ok(Session {
                shared,
                thread: Some(thread),
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    "video start gave no answer in {} s; stopping it before another session starts",
                    START_LIMIT.as_secs()
                );
                shared.abandoned.store(true, Ordering::Release);
                shared.stopping.store(true, Ordering::Release);
                shared.stop.set();
                TIMED_OUT.park(thread);
                Err(START_TIMED_OUT.to_string())
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
                Err(NO_ENCODER.to_string())
            }
        }
    }

    pub(crate) fn stats(&self) -> VideoStats {
        self.shared.stats.lock().clone()
    }

    pub(crate) fn request_keyframe(&self) {
        self.shared.keyframe.store(true, Ordering::Release);
    }

    pub(crate) fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.shared.stopping.store(true, Ordering::Release);
            self.shared.stop.set();
            let _ = thread.join();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shutdown();
    }
}

static TIMED_OUT: Parked = Parked::new();

fn send_ended(sink: &Sender<MediaEvent>, shared: &Shared, mut event: MediaEvent) {
    loop {
        match sink.try_send(event) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => return,
            Err(TrySendError::Full(_)) if shared.stopping.load(Ordering::Acquire) => {
                tracing::debug!("video queue is full while stopping; skipping the end notice");
                return;
            }
            Err(TrySendError::Full(back)) => {
                event = back;
                std::thread::sleep(ENDED_RETRY);
            }
        }
    }
}

enum Engine {
    Hardware {
        encoder: Box<dyn GpuEncoder>,
        pool: SamplePool,
        last: Option<IMFSample>,
        packetizer: Box<Packetizer>,
    },
    Cpu(Box<CpuPath>),
}

struct Pipeline {
    gpu: Gpu,
    engine: Engine,
    stats: VideoStats,
    targets: usize,
}

fn find_adapter<'list>(
    list: &'list [DxgiAdapter],
    luid: Option<&str>,
) -> Option<&'list DxgiAdapter> {
    let luid = luid?;
    list.iter().find(|adapter| adapter.luid == luid)
}

struct Opening<'ctx> {
    list: &'ctx [DxgiAdapter],
    options: &'ctx VideoOptions,
    size: (u32, u32),
    pacer: Pacer,
    track_id: u32,
    sink: &'ctx Sender<MediaEvent>,
}

impl Opening<'_> {
    fn open(&self, step: &Step) -> windows::core::Result<Pipeline> {
        match step {
            Step::Hardware { luid, codec, index } => self.hardware(luid, *codec, *index),
            Step::Cpu { luid } => self.cpu(luid.as_deref()),
        }
    }

    fn setup(&self, codec: VideoCodec, bitrate: u32, worker_threads: Option<u32>) -> EncoderSetup {
        let fps = self.pacer.fps();
        EncoderSetup {
            codec,
            width: self.size.0,
            height: self.size.1,
            fps,
            bitrate,
            gop: (self.options.keyframe_interval_s.max(1) * fps).saturating_mul(ENCODER_GOP_SLACK),
            worker_threads,
        }
    }

    fn stats(
        &self,
        encoder: String,
        hardware: bool,
        codec: VideoCodec,
        bitrate: u32,
    ) -> VideoStats {
        VideoStats {
            encoder,
            hardware,
            codec: Some(codec),
            width: self.size.0,
            height: self.size.1,
            fps: self.pacer.fps(),
            bitrate,
            ..VideoStats::default()
        }
    }

    fn hardware(
        &self,
        luid: &str,
        codec: VideoCodec,
        index: usize,
    ) -> windows::core::Result<Pipeline> {
        let (width, height) = self.size;
        let fps = self.pacer.fps();
        let adapter =
            find_adapter(self.list, Some(luid)).ok_or_else(windows::core::Error::empty)?;
        let activate = hardware_encoders(luid, codec)
            .into_iter()
            .nth(index)
            .ok_or_else(windows::core::Error::empty)?;
        let gpu = Gpu::reuse_or_create(Some(&adapter.adapter))?;
        let bitrate = self
            .options
            .quality
            .bitrate(width, height, fps, codec != VideoCodec::H264);
        let encoder = Box::new(HardwareEncoder::open(
            activate,
            &gpu,
            &self.setup(codec, bitrate, None),
        )?);
        let surfaces = (GPU_SURFACES, gpu_surfaces_most());
        let pool = SamplePool::gpu(&gpu.manager, self.size, fps, surfaces)?;
        let packetizer = Box::new(Packetizer::new(
            codec,
            self.track_id,
            width,
            height,
            self.pacer,
            self.sink.clone(),
        ));
        let label = hardware_label(&vendor_label(adapter.vendor_id, &adapter.name), codec);
        let stats = self.stats(label, true, codec, bitrate);
        tracing::info!(
            "video encoder {} on {} at {} kbps {}",
            stats.encoder,
            adapter.name,
            bitrate / 1000,
            encoder.rate_mode()
        );
        Ok(Pipeline {
            gpu,
            engine: Engine::Hardware {
                encoder,
                pool,
                last: None,
                packetizer,
            },
            stats,
            targets: saturate::<usize, _>(surfaces.1),
        })
    }

    fn cpu(&self, luid: Option<&str>) -> windows::core::Result<Pipeline> {
        let (width, height) = self.size;
        let fps = self.pacer.fps();
        let adapter = find_adapter(self.list, luid);
        let gpu = Gpu::reuse_or_create(adapter.map(|item| &item.adapter))?;
        let bitrate = self.options.quality.bitrate(width, height, fps, false);
        let setup = self.setup(VideoCodec::H264, bitrate, Some(WORKER_THREADS));
        let encoder = SoftwareEncoder::start(setup, self.track_id, self.pacer, self.sink.clone())
            .map_err(|error| {
            tracing::warn!("software encoder failed: {error}");
            windows::core::Error::empty()
        })?;
        tracing::info!(
            "video encoder H.264 software at {} kbps {}",
            bitrate / 1000,
            encoder.rate_mode
        );
        let path = CpuPath::new(&gpu, self.size, fps, encoder)?;
        Ok(Pipeline {
            gpu,
            engine: Engine::Cpu(Box::new(path)),
            stats: self.stats(cpu_label(), false, VideoCodec::H264, bitrate),
            targets: 1,
        })
    }
}

struct Running {
    pipeline: Pipeline,
    capture: Capture,
    converter: Converter,
}

fn prepare(
    options: &VideoOptions,
    pacer: Pacer,
    track_id: u32,
    sink: &Sender<MediaEvent>,
    shared: &Shared,
) -> Result<Running, String> {
    if shared.abandoned.load(Ordering::Acquire) {
        return Err(START_TIMED_OUT.to_string());
    }
    if !capture::supported() {
        return Err(NOT_SUPPORTED.to_string());
    }
    let item = capture::create_item(options.target).map_err(|error| {
        tracing::warn!("capture item failed: {error}");
        CANNOT_CAPTURE.to_string()
    })?;
    let source = item_size(&item);
    if source.0 == 0 || source.1 == 0 {
        return Err(CANNOT_CAPTURE.to_string());
    }
    let size = options.resolution.fit(source.0, source.1);
    let inventory = WinGpus::new();
    let adapters = inventory.adapters();
    let showing = inventory.adapter_showing(options.target);
    let steps = plan(&adapters, showing.as_deref(), options);
    let opening = Opening {
        list: &inventory.list,
        options,
        size,
        pacer,
        track_id,
        sink,
    };
    let mut pipeline = None;
    for step in &steps {
        if shared.abandoned.load(Ordering::Acquire) {
            return Err(START_TIMED_OUT.to_string());
        }
        match opening.open(step) {
            Ok(built_pipeline) => {
                pipeline = Some(built_pipeline);
                break;
            }
            Err(error) => tracing::warn!("encoder step {step:?} failed: {error}"),
        }
    }
    let pipeline = pipeline.ok_or_else(|| NO_ENCODER.to_string())?;
    let hdr_info = inventory.hdr_info(options.target);
    let mut tonemapper = if hdr_info.is_hdr {
        match ToneMapper::new(&pipeline.gpu, hdr_info) {
            Ok(mapper) => Some(mapper),
            Err(error) => {
                tracing::warn!(
                    "HDR tone mapper setup failed ({error}); falling back to BGRA8 capture"
                );
                None
            }
        }
    } else {
        None
    };
    let requested_format = select_capture_format(hdr_info, tonemapper.is_some());
    let capture = Capture::start(
        options.target,
        item,
        &pipeline.gpu.winrt_device,
        options.capture_cursor,
        requested_format,
    )
    .map_err(|error| {
        tracing::warn!("capture start failed: {error}");
        CANNOT_CAPTURE.to_string()
    })?;
    if !capture.format.is_hdr() {
        tonemapper = None;
    }
    let converter = Converter::new(
        &pipeline.gpu,
        source,
        size,
        pacer.fps(),
        pipeline.targets,
        tonemapper,
    )
    .map_err(|error| {
        tracing::warn!("video processor failed: {error}");
        NO_ENCODER.to_string()
    })?;
    if shared.abandoned.load(Ordering::Acquire) {
        return Err(START_TIMED_OUT.to_string());
    }
    tracing::info!(
        "capture format hdr={} display_hdr={} max_nits={:.0} sdr_white_nits={:.0}",
        capture.format.is_hdr(),
        hdr_info.is_hdr,
        hdr_info.max_luminance_nits,
        hdr_info.sdr_white_nits
    );
    Ok(Running {
        pipeline,
        capture,
        converter,
    })
}

fn run(
    options: &VideoOptions,
    zero: Hns,
    track_id: u32,
    sink: &Sender<MediaEvent>,
    shared: &Arc<Shared>,
    ready: &Sender<Result<(), String>>,
) {
    let _apartment = Apartment::mta();
    let Ok(_mf) = MediaFoundation::start() else {
        let _ = ready.send(Err(NO_ENCODER.to_string()));
        return;
    };
    let pacer = Pacer::new(options.fps, zero);
    let Ok(timer) = TickTimer::new() else {
        let _ = ready.send(Err(NO_ENCODER.to_string()));
        return;
    };
    let mut running = match prepare(options, pacer, track_id, sink, shared) {
        Ok(session_running) => session_running,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    if shared.abandoned.load(Ordering::Acquire) {
        finish(running);
        return;
    }
    *shared.stats.lock() = running.pipeline.stats.clone();
    let features = &running.capture.features;
    tracing::info!(
        "capture border_off={} cursor={} min_interval={} high_resolution_timer={} hdr={}",
        features.border_off,
        features.cursor_setting,
        features.min_interval,
        timer.high_resolution,
        running.capture.format.is_hdr()
    );
    let _ = ready.send(Ok(()));
    let _mmcss = MmcssTask::join("Capture");
    bt_core::win::thread_full_speed();
    let grid =
        KeyframeGrid::new(u64::from(options.keyframe_interval_s.max(1)) * u64::from(pacer.fps()));
    let error = tick_loop(&mut running, &pacer, &timer, shared, options.target, grid);
    let stats = shared.stats.lock().clone();
    tracing::info!(
        "capture delivered {} frames, {} resizes; encoded {} frames, {} repeated, {} dropped",
        running.capture.frames_arrived(),
        running.capture.resizes(),
        stats.frames,
        stats.repeated,
        stats.dropped
    );
    finish(running);
    if !shared.abandoned.load(Ordering::Acquire) {
        send_ended(
            sink,
            shared,
            MediaEvent::Ended {
                track: track_id,
                error: error.map(str::to_string),
            },
        );
    }
}

fn arm(timer: &TickTimer, pacer: &Pacer, last: Option<u64>) {
    let now = clock::now();
    let wait = match last {
        Some(last) => pacer.wait_until_next(now, last).0,
        None => (pacer.tick_time(0).0 - now.0).max(0),
    };
    let _ = timer.arm_after(wait);
}

fn failure_reason(gpu: &Gpu, fallback: &'static str) -> &'static str {
    if gpu.removed_reason().is_some() {
        DEVICE_LOST
    } else {
        fallback
    }
}
