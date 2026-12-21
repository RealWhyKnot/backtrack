use std::sync::Arc;
use std::thread::JoinHandle;

use bt_core::media::{MediaEvent, VideoCodec};
use bt_num::saturate;
use crossbeam_channel::{Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Media::MediaFoundation::{
    CLSID_MSH264EncoderMFT, IMF2DBuffer, IMFSample, IMFTransform, MF_E_BUFFERTOOSMALL,
    MF_E_NOTACCEPTING, MFCreateMemoryBuffer, MFCreateSample,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

use crate::pacing::Pacer;
use crate::packetize::{EncodedFrame, Packetizer};
use crate::win::convert::{Converter, nv12_texture, staging_nv12};
use crate::win::device::Gpu;
use crate::win::mft::force_keyframe;
use crate::win::pool::SamplePool;
use crate::win::sys::{Apartment, MediaFoundation};
use crate::win::transform::{EncoderSetup, Transform};

const RING: usize = 3;
const LAG: u64 = 2;
pub(super) const WORKER_THREADS: u32 = 4;
const QUEUE: usize = 2;

struct SendSample(IMFSample);

// SAFETY: the sample is handed off whole and only the receiving thread touches it after the move.
unsafe impl Send for SendSample {}

enum Job {
    Frame {
        sample: SendSample,
        tick: u64,
        keyframe: bool,
    },
    Finish,
}

pub(super) struct SoftwareEncoder {
    jobs: Sender<Job>,
    thread: Option<JoinHandle<()>>,
    failure: Arc<Mutex<Option<String>>>,
    pub rate_mode: &'static str,
}

fn encode_loop(
    mut core: Transform,
    jobs: &Receiver<Job>,
    mut packetizer: Packetizer,
    pacer: Pacer,
    failure: &Arc<Mutex<Option<String>>>,
) {
    let mut scratch = Vec::with_capacity(1 << 20);
    let mut deliver = |out: crate::win::transform::Output<'_>| {
        packetizer.push(&EncodedFrame {
            data: out.data,
            sample_time: out.time,
            clean_point: out.clean_point,
            sequence_header: out.header,
        });
    };
    let fail = |error: windows::core::Error| {
        *failure.lock() = Some(format!("{error}"));
    };
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Frame {
                sample,
                tick,
                keyframe,
            } => {
                let sample = sample.0;
                // SAFETY: `sample` is a live sample, and both times are passed by value.
                let timed = unsafe {
                    sample
                        .SetSampleTime(pacer.sample_time(tick))
                        .and_then(|()| sample.SetSampleDuration(pacer.sample_duration()))
                };
                if let Err(error) = timed {
                    fail(error);
                    return;
                }
                if keyframe && let Some(api) = &core.api {
                    force_keyframe(api);
                }
                let mut result = core.encode(&sample);
                if matches!(&result, Err(error) if error.code() == MF_E_NOTACCEPTING) {
                    if let Err(error) = core.pull(&mut scratch, false, &mut deliver) {
                        fail(error);
                        return;
                    }
                    result = core.encode(&sample);
                }
                if let Err(error) =
                    result.and_then(|()| core.pull(&mut scratch, false, &mut deliver).map(|_| ()))
                {
                    fail(error);
                    return;
                }
            }
            Job::Finish => {
                core.end_of_stream();
                let _ = core.pull(&mut scratch, false, &mut deliver);
                return;
            }
        }
    }
}

impl SoftwareEncoder {
    pub(super) fn start(
        setup: EncoderSetup,
        track_id: u32,
        pacer: Pacer,
        sink: Sender<MediaEvent>,
    ) -> Result<SoftwareEncoder, String> {
        let (jobs, receiver) = crossbeam_channel::bounded::<Job>(QUEUE);
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<&'static str, String>>(1);
        let failure = Arc::new(Mutex::new(None));
        let thread_failure = Arc::clone(&failure);
        let thread = std::thread::Builder::new()
            .name("bt-video-cpu".into())
            .spawn(move || {
                let _apartment = Apartment::mta();
                let _mf = match MediaFoundation::start() {
                    Ok(mf) => mf,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("{error}")));
                        return;
                    }
                };
                let _ =
                    // SAFETY: GetCurrentThread returns a pseudo-handle for this thread that never needs closing.
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
                // SAFETY: COM is initialised on this thread, and the CLSID is a static.
                let opened = unsafe {
                    CoCreateInstance::<_, IMFTransform>(
                        &CLSID_MSH264EncoderMFT,
                        None,
                        CLSCTX_INPROC_SERVER,
                    )
                }
                .and_then(|transform| Transform::configure(transform, &setup, None))
                .and_then(|core| core.begin().map(|()| core));
                let core = match opened {
                    Ok(core) => core,
                    Err(error) => {
                        let _ = ready_tx.send(Err(format!("{error}")));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(core.rate_mode));
                let packetizer = Packetizer::new(
                    VideoCodec::H264,
                    track_id,
                    setup.width,
                    setup.height,
                    pacer,
                    sink,
                );
                encode_loop(core, &receiver, packetizer, pacer, &thread_failure);
            })
            .map_err(|error| format!("Couldn't start the video encoder thread: {error}"))?;
        match ready_rx.recv() {
            Ok(Ok(rate_mode)) => Ok(SoftwareEncoder {
                jobs,
                thread: Some(thread),
                failure,
                rate_mode,
            }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err("encoder thread exited".into())
            }
        }
    }

    pub(super) fn failure(&self) -> Option<String> {
        if let Some(error) = self.failure.lock().clone() {
            return Some(error);
        }
        if self
            .thread
            .as_ref()
            .is_some_and(std::thread::JoinHandle::is_finished)
        {
            return Some("encoder thread exited".into());
        }
        None
    }

    fn submit(&self, sample: IMFSample, tick: u64, keyframe: bool) -> bool {
        match self.jobs.try_send(Job::Frame {
            sample: SendSample(sample),
            tick,
            keyframe,
        }) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }

    pub(super) fn finish(mut self) {
        let _ = self.jobs.send(Job::Finish);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for SoftwareEncoder {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = self.jobs.send(Job::Finish);
            let _ = thread.join();
        }
    }
}

pub(super) struct CpuPath {
    render: ID3D11Texture2D,
    ring: Vec<(ID3D11Texture2D, Option<(u64, bool)>)>,
    pool: SamplePool,
    size: (u32, u32),
    has_frame: bool,
    keyframe_owed: bool,
    pub encoder: SoftwareEncoder,
}

pub(super) enum Submitted {
    Queued,
    Dropped,
}

impl CpuPath {
    pub(super) fn new(
        gpu: &Gpu,
        size: (u32, u32),
        fps: u32,
        encoder: SoftwareEncoder,
    ) -> windows::core::Result<CpuPath> {
        let render = nv12_texture(gpu, size, D3D11_BIND_RENDER_TARGET)?;
        let mut ring = Vec::with_capacity(RING);
        for _ in 0..RING {
            ring.push((staging_nv12(gpu, size)?, None));
        }
        let pool = SamplePool::memory(
            size,
            fps,
            saturate::<u32, _>(RING) + saturate::<u32, _>(QUEUE) + 1,
        )?;
        Ok(CpuPath {
            render,
            ring,
            pool,
            size,
            has_frame: false,
            keyframe_owed: false,
            encoder,
        })
    }

    pub(super) fn has_frame(&self) -> bool {
        self.has_frame
    }

    pub(super) fn convert(
        &mut self,
        converter: &mut Converter,
        source: &ID3D11Texture2D,
        content: (u32, u32),
    ) -> windows::core::Result<()> {
        converter.convert(source, content, &self.render, 0)?;
        self.has_frame = true;
        Ok(())
    }

    pub(super) fn tick(
        &mut self,
        gpu: &Gpu,
        tick: u64,
        keyframe: bool,
    ) -> windows::core::Result<Vec<Submitted>> {
        let slot = saturate::<usize, _>(tick % saturate::<u64, _>(RING));
        let mut results = Vec::new();
        if self.ring[slot].1.is_some() {
            results.extend(self.read_slot(gpu, slot, false)?);
        }
        // SAFETY: both textures share a size and format and were made on this device.
        unsafe { gpu.context.CopyResource(&self.ring[slot].0, &self.render) };
        self.ring[slot].1 = Some((tick, keyframe));
        let ready = (tick + saturate::<u64, _>(RING) - LAG) % saturate::<u64, _>(RING);
        let ready = saturate::<usize, _>(ready);
        if ready != slot
            && let Some((pending, _)) = self.ring[ready].1
            && pending + LAG <= tick
        {
            results.extend(self.read_slot(gpu, ready, true)?);
        }
        Ok(results)
    }

    pub(super) fn flush(&mut self, gpu: &Gpu) -> Vec<Submitted> {
        let mut order: Vec<(u64, usize)> = self
            .ring
            .iter()
            .enumerate()
            .filter_map(|(idx, (_, pending))| pending.map(|(tick, _)| (tick, idx)))
            .collect();
        order.sort_unstable();
        let mut results = Vec::new();
        for (_, slot) in order {
            if let Ok(read) = self.read_slot(gpu, slot, false) {
                results.extend(read);
            }
        }
        results
    }

    fn read_slot(
        &mut self,
        gpu: &Gpu,
        slot: usize,
        try_first: bool,
    ) -> windows::core::Result<Option<Submitted>> {
        let Some((tick, keyframe)) = self.ring[slot].1 else {
            return Ok(None);
        };
        let staging = self.ring[slot].0.clone();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let flags = if try_first {
            saturate::<u32, _>(D3D11_MAP_FLAG_DO_NOT_WAIT.0)
        } else {
            0
        };
        // SAFETY: `staging` is a CPU-readable texture on this device, and `mapped` is a writable local.
        let first = unsafe {
            gpu.context
                .Map(&staging, 0, D3D11_MAP_READ, flags, Some(&raw mut mapped))
        };
        match first {
            Ok(()) => {}
            // SAFETY: `staging` is a CPU-readable texture on this device, and `mapped` is a writable local.
            Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => unsafe {
                gpu.context
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))?;
            },
            Err(error) => return Err(error),
        }
        self.ring[slot].1 = None;
        let sample = self.fill_sample(&mapped);
        // SAFETY: `staging` was mapped above and is unmapped exactly once.
        unsafe { gpu.context.Unmap(&staging, 0) };
        let sample = sample?;
        let keyframe = keyframe || self.keyframe_owed;
        let queued = self.encoder.submit(sample, tick, keyframe);
        self.keyframe_owed = keyframe && !queued;
        Ok(Some(if queued {
            Submitted::Queued
        } else {
            Submitted::Dropped
        }))
    }

    fn fill_sample(&self, mapped: &D3D11_MAPPED_SUBRESOURCE) -> windows::core::Result<IMFSample> {
        let (width, height) = self.size;
        let sample = if let Some(sample) = self.pool.take() {
            sample
        } else {
            // SAFETY: Media Foundation is started, and MFCreateSample takes no arguments.
            let sample = unsafe { MFCreateSample() }?;
            // SAFETY: Media Foundation is started, and the size is passed by value.
            let buffer = unsafe { MFCreateMemoryBuffer(width * height * 3 / 2) }?;
            // SAFETY: `sample` and `buffer` are both live.
            unsafe { sample.AddBuffer(&buffer) }?;
            sample
        };
        // SAFETY: `sample` holds the buffer added above.
        let buffer = unsafe { sample.GetBufferByIndex(0) }?;
        let total = saturate::<usize, _>(width) * saturate::<usize, _>(height) * 3 / 2;
        let src = mapped.pData.cast_const().cast::<u8>();
        let pitch = saturate::<usize, _>(mapped.RowPitch);
        if let Ok(planar) = windows::core::Interface::cast::<IMF2DBuffer>(&buffer) {
            let mut dst = std::ptr::null_mut();
            let mut dst_pitch = 0i32;
            // SAFETY: `dst` and `dst_pitch` are writable locals.
            unsafe { planar.Lock2D(&raw mut dst, &raw mut dst_pitch) }?;
            let dst_pitch = saturate::<usize, _>(dst_pitch);
            // SAFETY: `src` is a mapped NV12 frame of `pitch` rows, and `dst` is a locked NV12 buffer of `dst_pitch` rows, both `height` * 3 / 2 rows tall.
            unsafe { copy_nv12(src, pitch, dst, dst_pitch, width, height) };
            // SAFETY: `planar` was locked above and is unlocked exactly once.
            unsafe { planar.Unlock2D() }?;
        } else {
            let mut dst = std::ptr::null_mut();
            let mut max = 0u32;
            // SAFETY: `dst` and `max` are writable locals.
            unsafe { buffer.Lock(&raw mut dst, Some(&raw mut max), None) }?;
            if saturate::<usize, _>(max) < total {
                // SAFETY: `buffer` was locked above and is unlocked exactly once on this path.
                unsafe { buffer.Unlock() }?;
                return Err(windows::core::Error::from_hresult(MF_E_BUFFERTOOSMALL));
            }
            // SAFETY: `src` is a mapped NV12 frame, and the check above made sure `dst` holds `max` bytes, enough for a packed frame.
            unsafe { copy_nv12(src, pitch, dst, saturate::<usize, _>(width), width, height) };
            // SAFETY: `buffer` was locked above and is unlocked exactly once on this path.
            unsafe { buffer.Unlock() }?;
        }
        // SAFETY: `total` is no larger than the buffer's max length.
        unsafe { buffer.SetCurrentLength(saturate::<u32, _>(total)) }?;
        Ok(sample)
    }
}

unsafe fn copy_nv12(
    src: *const u8,
    src_pitch: usize,
    dst: *mut u8,
    dst_pitch: usize,
    width: u32,
    height: u32,
) {
    let width = saturate::<usize, _>(width);
    let height = saturate::<usize, _>(height);
    let rows = height + height / 2;
    for row in 0..rows {
        // SAFETY: the caller guarantees both planes hold `height` * 3 / 2 rows of their pitch, and pitch is at least `width`.
        unsafe {
            std::ptr::copy_nonoverlapping(
                src.add(row * src_pitch),
                dst.add(row * dst_pitch),
                width,
            );
        }
    }
}
