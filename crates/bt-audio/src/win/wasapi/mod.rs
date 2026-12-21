use std::sync::Arc;
use std::time::{Duration, Instant};

use bt_core::clock::Hns;
use bt_num::saturate;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, EDataFlow, ERole, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, WAVEFORMATEX, eCapture, eCommunications, eConsole, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};

use super::devices::{DeviceWatch, active_by_id, default_id, device_id, enumerator};
use super::format::{float_stereo, parse, pcm16_stereo};
use crate::dsp::channels::{Downmix, StreamFormat};
use crate::engine::StopSignal;
use crate::source::{Capture, Poll, Source, SourceKind};
use bt_core::win::{Apartment, Event, MmcssTask, Woke, wait_any};

const BUFFER_HNS: i64 = 1_000_000;
const WAIT_MS: u32 = 100;
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_LONGEST: Duration = Duration::from_secs(60);
const LOST_RETRY: Duration = Duration::from_millis(200);
const SETTLED_PACKETS: u32 = 50;

fn retry_delay(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    RETRY_FIRST
        .saturating_mul(1 << doublings)
        .min(RETRY_LONGEST)
}

#[derive(Debug, Default)]
struct Retry {
    failures: u32,
    streak: u32,
    reported: bool,
    good: u32,
}

impl Retry {
    fn failed(&mut self) -> (Duration, bool) {
        self.failures = self.failures.saturating_add(1);
        self.streak = self.streak.saturating_add(1);
        let first = !self.reported;
        self.reported = true;
        (retry_delay(self.failures), first)
    }

    fn lost(&mut self) -> (Duration, bool) {
        let (delay, first) = self.failed();
        match self.failures {
            1 => (LOST_RETRY, first),
            _ => (delay, first),
        }
    }

    fn restart(&mut self) {
        self.failures = 0;
    }

    fn opened(&mut self) {
        self.good = 0;
    }

    fn packet(&mut self) -> Option<u32> {
        if self.good >= SETTLED_PACKETS {
            return None;
        }
        self.good += 1;
        if self.good < SETTLED_PACKETS {
            return None;
        }
        let streak = self.reported.then_some(self.streak);
        *self = Retry {
            good: SETTLED_PACKETS,
            ..Retry::default()
        };
        streak
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Endpoint {
    SystemLoopback,
    Microphone(Option<String>),
    Process(u32),
}

pub(crate) struct OpenStream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: StreamFormat,
    downmix: Downmix,
}

impl Drop for OpenStream {
    fn drop(&mut self) {
        // SAFETY: `self.client` is a live IAudioClient owned by this stream.
        let _ = unsafe { self.client.Stop() };
    }
}

fn initialize(
    client: &IAudioClient,
    flags: u32,
    format: *const WAVEFORMATEX,
) -> windows::core::Result<()> {
    // SAFETY: `format` is the mix format the client returned, still allocated for this call.
    unsafe { client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER_HNS, 0, format, None) }
}

fn finish_open(
    client: IAudioClient,
    format: StreamFormat,
    event: Option<HANDLE>,
) -> Result<OpenStream, String> {
    // SAFETY: `client` is initialised, and `event` is an owned event handle that outlives the stream.
    unsafe {
        if let Some(event) = event {
            client
                .SetEventHandle(event)
                .map_err(|err| format!("SetEventHandle failed: {err}"))?;
        }
        let capture: IAudioCaptureClient = client
            .GetService()
            .map_err(|err| format!("GetService failed: {err}"))?;
        let downmix = format.downmix();
        Ok(OpenStream {
            client,
            capture,
            format,
            downmix,
        })
    }
}

fn open_device(
    device: &IMMDevice,
    loopback: bool,
    event: Option<HANDLE>,
) -> Result<OpenStream, String> {
    // SAFETY: COM is initialised on this thread, and the mix format is freed once after it is parsed.
    unsafe {
        let client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|err| format!("Activate failed: {err}"))?;
        let mix = client
            .GetMixFormat()
            .map_err(|err| format!("GetMixFormat failed: {err}"))?;
        let parsed = parse(&*mix);
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
        if loopback {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        let init = initialize(&client, flags, mix);
        CoTaskMemFree(Some(mix.cast_const().cast()));
        let format = parsed?;
        init.map_err(|err| format!("Initialize failed: {err}"))?;
        finish_open(client, format, event)
    }
}

pub(crate) fn open_process_loopback_with(
    pid: u32,
    event: Option<HANDLE>,
) -> Result<OpenStream, String> {
    let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
        | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
    if !super::process::is_running(pid) {
        return Err(format!("game process {pid} isn't running"));
    }
    let mut last_error = String::new();
    for wave in [float_stereo(48_000), pcm16_stereo(48_000)] {
        let client = super::process::activate(pid)?;
        match initialize(&client, flags, &raw const wave) {
            Ok(()) => return finish_open(client, parse(&wave)?, event),
            Err(error) => last_error = format!("Initialize failed: {error}"),
        }
    }
    Err(last_error)
}

pub(crate) fn open_process_loopback(pid: u32) -> Result<OpenStream, String> {
    open_process_loopback_with(pid, None)
}

pub(crate) struct WasapiSource {
    stream: Option<OpenStream>,
    _watch: Option<DeviceWatch>,
    enumerator: Option<IMMDeviceEnumerator>,
    kind: SourceKind,
    endpoint: Endpoint,
    stop: Arc<StopSignal>,
    data_ready: Event,
    changed: Arc<Event>,
    fresh: bool,
    device: Option<String>,
    retry_at: Option<Instant>,
    retry: Retry,
    stereo: Vec<f32>,
    _mmcss: Option<MmcssTask>,
    _com: Apartment,
}

// SAFETY: the source owns its COM apartment and is only used by one thread at a time after it moves.
unsafe impl Send for WasapiSource {}

impl WasapiSource {
    pub(crate) fn open(endpoint: Endpoint, stop: Arc<StopSignal>) -> Result<WasapiSource, String> {
        let com = Apartment::mta();
        let mmcss = MmcssTask::join("Audio");
        if mmcss.is_none() {
            tracing::warn!("audio thread could not join MMCSS");
        }
        let kind = match endpoint {
            Endpoint::SystemLoopback => SourceKind::System,
            Endpoint::Microphone(_) => SourceKind::Microphone,
            Endpoint::Process(_) => SourceKind::Game,
        };
        let changed = Arc::new(super::auto_event()?);
        let (enumerator, watch) = if let Endpoint::Process(_) = &endpoint {
            (None, None)
        } else {
            let enumerator =
                enumerator().map_err(|err| format!("Couldn't reach the audio service: {err}"))?;
            let (flow, role) = Self::default_role(&endpoint);
            let watch = DeviceWatch::start(&enumerator, flow, role, Arc::clone(&changed));
            (Some(enumerator), watch)
        };
        let mut source = WasapiSource {
            kind,
            endpoint,
            stop,
            data_ready: super::auto_event()?,
            changed,
            stream: None,
            fresh: true,
            device: None,
            retry_at: None,
            retry: Retry::default(),
            stereo: Vec::with_capacity(4096),
            _watch: watch,
            enumerator,
            _mmcss: mmcss,
            _com: com,
        };
        match source.open_stream() {
            Ok(()) => {}
            Err(error) if matches!(source.endpoint, Endpoint::Process(_)) => return Err(error),
            Err(error) => {
                tracing::warn!(
                    "{:?} audio not available yet, will retry: {error}",
                    source.kind
                );
                let (delay, _) = source.retry.failed();
                source.retry_at = Some(Instant::now() + delay);
            }
        }
        Ok(source)
    }

    fn default_role(endpoint: &Endpoint) -> (EDataFlow, ERole) {
        match endpoint {
            Endpoint::Microphone(_) => (eCapture, eCommunications),
            _ => (eRender, eConsole),
        }
    }

    fn chosen_id(&self) -> Option<&str> {
        match &self.endpoint {
            Endpoint::Microphone(Some(id)) if !id.is_empty() => Some(id),
            _ => None,
        }
    }

    fn pick_device(&self, enumerator: &IMMDeviceEnumerator) -> Result<IMMDevice, String> {
        if let Some(id) = self.chosen_id() {
            if let Some(device) = active_by_id(enumerator, id) {
                return Ok(device);
            }
            tracing::warn!(
                "microphone {id} isn't available, using the default communications microphone"
            );
        }
        let (flow, role) = Self::default_role(&self.endpoint);
        // SAFETY: `enumerator` is a live IMMDeviceEnumerator.
        unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) }
            .map_err(|err| format!("no audio device: {err}"))
    }

    fn wanted_device(&self) -> Option<String> {
        let enumerator = self.enumerator.as_ref()?;
        if let Some(id) = self.chosen_id()
            && active_by_id(enumerator, id).is_some()
        {
            return Some(id.to_string());
        }
        let (flow, role) = Self::default_role(&self.endpoint);
        default_id(enumerator, flow, role)
    }

    fn open_stream(&mut self) -> Result<(), String> {
        self.stream = None;
        let event = Some(self.data_ready.raw());
        let stream = match &self.endpoint {
            Endpoint::Process(pid) => open_process_loopback_with(*pid, event)?,
            endpoint => {
                let loopback = matches!(endpoint, Endpoint::SystemLoopback);
                let enumerator = self.enumerator.as_ref().ok_or("no device enumerator")?;
                let device = self.pick_device(enumerator)?;
                self.device = device_id(&device).ok();
                open_device(&device, loopback, event)?
            }
        };
        // SAFETY: `stream.client` is initialised.
        unsafe { stream.client.Start() }.map_err(|err| format!("Start failed: {err}"))?;
        tracing::info!(
            "{:?} audio open: {} Hz, {} ch, {:?}, mask {:#x}",
            self.kind,
            stream.format.rate,
            stream.format.channels,
            stream.format.kind,
            stream.format.channel_mask
        );
        self.stream = Some(stream);
        self.fresh = true;
        self.retry_at = None;
        self.retry.opened();
        Ok(())
    }

    fn device_changed(&mut self) {
        let wanted = match self.endpoint {
            Endpoint::Process(_) => self.device.clone(),
            _ => self.wanted_device(),
        };
        if self.stream.is_some() && wanted == self.device {
            return;
        }
        tracing::info!("{:?} audio device changed, reopening", self.kind);
        self.retry.restart();
        self.reopen();
    }

    fn reopen(&mut self) {
        if let Err(error) = self.open_stream() {
            let (delay, first) = self.retry.failed();
            if first {
                tracing::warn!(
                    "{:?} audio reopen failed, will keep trying quietly: {error}",
                    self.kind
                );
            } else {
                tracing::debug!("{:?} audio reopen failed again: {error}", self.kind);
            }
            self.retry_at = Some(Instant::now() + delay);
        }
    }

    fn lose_stream(&mut self, error: &windows::core::Error) {
        let (delay, first) = self.retry.lost();
        if first {
            tracing::warn!("{:?} audio stream lost: {error}", self.kind);
        } else {
            tracing::debug!("{:?} audio stream lost again: {error}", self.kind);
        }
        self.stream = None;
        self.retry_at = Some(Instant::now() + delay);
    }

    fn settle(&mut self) {
        if let Some(failures) = self.retry.packet() {
            let tries = if failures == 1 { "try" } else { "tries" };
            tracing::info!(
                "{:?} audio is back after {failures} failed {tries}",
                self.kind
            );
        }
    }

    fn read_packet(&mut self) -> Result<Option<PacketInfo>, windows::core::Error> {
        let Some(stream) = self.stream.as_ref() else {
            return Ok(None);
        };
        // SAFETY: the packet is read only within GetBuffer's frame count and released before the block ends.
        unsafe {
            if stream.capture.GetNextPacketSize()? == 0 {
                return Ok(None);
            }
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            let mut device_position = 0u64;
            let mut qpc_position = 0u64;
            stream.capture.GetBuffer(
                &raw mut data,
                &raw mut frames,
                &raw mut flags,
                Some(&raw mut device_position),
                Some(&raw mut qpc_position),
            )?;
            let arrival = bt_core::clock::now();
            self.stereo.clear();
            if flags & saturate::<u32, _>(AUDCLNT_BUFFERFLAGS_SILENT.0) != 0 || data.is_null() {
                self.stereo.resize(saturate::<usize, _>(frames) * 2, 0.0);
            } else {
                let bytes = std::slice::from_raw_parts(
                    data,
                    saturate::<usize, _>(frames) * stream.format.frame_bytes(),
                );
                stream
                    .downmix
                    .apply(stream.format.kind, bytes, &mut self.stereo);
            }
            stream.capture.ReleaseBuffer(frames)?;
            if frames == 0 {
                return Ok(None);
            }
            let rate = stream.format.rate;
            let timestamp_ok = qpc_position != 0
                && flags & saturate::<u32, _>(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0) == 0;
            let time = capture_stamp(timestamp_ok, qpc_position, arrival, frames, rate);
            let discontinuity = self.fresh
                || flags & saturate::<u32, _>(AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0) != 0;
            self.fresh = false;
            Ok(Some(PacketInfo {
                time,
                arrival,
                rate,
                discontinuity,
            }))
        }
    }
}

fn capture_stamp(
    timestamp_ok: bool,
    qpc_position: u64,
    arrival: Hns,
    frames: u32,
    rate: u32,
) -> Hns {
    if timestamp_ok {
        return Hns(qpc_position.cast_signed());
    }
    if rate == 0 {
        return arrival;
    }
    Hns(arrival.0 - i64::from(frames) * Hns::PER_SECOND / i64::from(rate))
}

struct PacketInfo {
    time: Hns,
    arrival: Hns,
    rate: u32,
    discontinuity: bool,
}

impl Source for WasapiSource {
    fn kind(&self) -> SourceKind {
        self.kind
    }

    fn poll(&mut self) -> Poll<'_> {
        loop {
            if self.stop.is_set() {
                return Poll::Stopped;
            }
            match self.read_packet() {
                Ok(Some(info)) => {
                    self.settle();
                    return Poll::Data(Capture {
                        time: info.time,
                        arrival: info.arrival,
                        rate: info.rate,
                        stereo: &self.stereo,
                        discontinuity: info.discontinuity,
                    });
                }
                Ok(None) => {}
                Err(error) => self.lose_stream(&error),
            }
            if self.stream.is_none() && self.retry_at.is_some_and(|at| Instant::now() >= at) {
                self.reopen();
                continue;
            }
            let handles = [
                self.stop.event().raw(),
                self.changed.raw(),
                self.data_ready.raw(),
            ];
            match wait_any(&handles, WAIT_MS) {
                Woke::Signaled(0) => return Poll::Stopped,
                Woke::Signaled(1) => self.device_changed(),
                Woke::Signaled(_) => {}
                Woke::TimedOut => {
                    return Poll::Idle {
                        now: bt_core::clock::now(),
                    };
                }
                Woke::Failed => {
                    std::thread::sleep(Duration::from_millis(u64::from(WAIT_MS)));
                    return Poll::Idle {
                        now: bt_core::clock::now(),
                    };
                }
            }
        }
    }
}
