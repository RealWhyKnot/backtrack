use std::sync::atomic::Ordering;

use bt_core::clock;
use bt_core::win::FOREVER;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;

use super::{
    DRAIN_LIMIT, ENCODER_FAILED, Engine, Pipeline, Running, SCREEN_GONE, Shared, WINDOW_CLOSED,
    arm, failure_reason,
};
use crate::Target;
use crate::pacing::{KeyframeGrid, Pacer};
use crate::packetize::{EncodedFrame, Packetizer};
use crate::win::convert::texture_of;
use crate::win::cpu::{CpuPath, Submitted};
use crate::win::device::Gpu;
use crate::win::hardware::Queued;
use crate::win::sys::{TickTimer, Woke, wait_any};
use crate::win::transform::Output;

pub(super) fn tick_loop(
    running: &mut Running,
    pacer: &Pacer,
    timer: &TickTimer,
    shared: &Shared,
    target: Target,
    mut grid: KeyframeGrid,
) -> Option<&'static str> {
    let mut last_tick: Option<u64> = None;
    arm(timer, pacer, None);
    let mut handles = vec![shared.stop.raw(), timer.handle()];
    if let Engine::Hardware { encoder, .. } = &running.pipeline.engine {
        handles.push(encoder.event_handle());
    }
    loop {
        let woke = match wait_any(&handles, FOREVER) {
            Woke::Signaled(index) => Some(index),
            Woke::TimedOut | Woke::Failed => None,
        };
        if let Engine::Hardware {
            encoder,
            packetizer,
            ..
        } = &mut running.pipeline.engine
            && encoder.pump(&mut |out| deliver(packetizer, &out)).is_err()
        {
            return Some(failure_reason(&running.pipeline.gpu, ENCODER_FAILED));
        }
        if let Engine::Cpu(path) = &running.pipeline.engine
            && path.encoder.failure().is_some()
        {
            return Some(failure_reason(&running.pipeline.gpu, ENCODER_FAILED));
        }
        match woke {
            Some(0) | None => return None,
            Some(1) => {}
            Some(_) => continue,
        }
        if running.capture.closed() || window_gone(target) {
            return Some(match target {
                Target::Window(_) => WINDOW_CLOSED,
                _ => SCREEN_GONE,
            });
        }
        let Some(due) = pacer.due(clock::now(), last_tick) else {
            arm(timer, pacer, last_tick);
            continue;
        };
        let requested = shared.keyframe.swap(false, Ordering::AcqRel);
        let keyframe = requested || grid.due(due.tick);
        let fill = due.skipped.min(u64::from(pacer.fps()) / 2);
        let mut filled = TickCounts::default();
        let mut failed = None;
        for missed in due.tick - fill..due.tick {
            match tick(running, pacer, missed, Beat::Gap) {
                Ok(counts) => {
                    filled.frames += counts.frames;
                    filled.repeated += counts.repeated;
                    filled.dropped += counts.dropped;
                }
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        let outcome = match failed {
            Some(error) => Err(error),
            None => tick(running, pacer, due.tick, Beat::Live { keyframe }),
        };
        let mut stats = shared.stats.lock();
        stats.dropped += due.skipped - fill + filled.dropped;
        stats.frames += filled.frames;
        stats.repeated += filled.repeated;
        match outcome {
            Ok(counts) => {
                if counts.took && keyframe {
                    grid.sent(due.tick);
                } else if !counts.took && requested {
                    shared.keyframe.store(true, Ordering::Release);
                }
                stats.frames += counts.frames;
                stats.repeated += counts.repeated;
                stats.dropped += counts.dropped;
            }
            Err(error) => {
                tracing::warn!("video tick failed: {error}");
                return Some(failure_reason(&running.pipeline.gpu, ENCODER_FAILED));
            }
        }
        drop(stats);
        last_tick = Some(due.tick);
        arm(timer, pacer, last_tick);
    }
}

fn window_gone(target: Target) -> bool {
    match target {
        // SAFETY: IsWindow only checks whether the handle names a live window.
        Target::Window(hwnd) => !unsafe {
            IsWindow(Some(HWND(std::ptr::without_provenance_mut(
                hwnd.cast_unsigned(),
            ))))
        }
        .as_bool(),
        _ => false,
    }
}

fn deliver(packetizer: &mut Packetizer, out: &Output<'_>) {
    packetizer.push(&EncodedFrame {
        data: out.data,
        sample_time: out.time,
        clean_point: out.clean_point,
        sequence_header: out.header,
    });
}

#[derive(Clone, Copy)]
enum Beat {
    Gap,
    Live { keyframe: bool },
}

#[derive(Default)]
struct TickCounts {
    took: bool,
    frames: u64,
    repeated: u64,
    dropped: u64,
}

fn tick(
    running: &mut Running,
    pacer: &Pacer,
    tick: u64,
    beat: Beat,
) -> windows::core::Result<TickCounts> {
    let (keyframe, fill) = match beat {
        Beat::Gap => (false, true),
        Beat::Live { keyframe } => (keyframe, false),
    };
    let Running {
        pipeline,
        capture,
        converter,
    } = running;
    let gpu = &pipeline.gpu;
    let frame = if fill { None } else { capture.take_latest() };
    let fresh = frame.is_some();
    let mut counts = TickCounts::default();
    match &mut pipeline.engine {
        Engine::Hardware {
            encoder,
            pool,
            last,
            ..
        } => {
            if frame.is_none() && last.is_none() {
                return Ok(counts);
            }
            let Some(sample) = pool.take() else {
                if let Some(frame) = frame {
                    frame.release();
                }
                counts.dropped = 1;
                return Ok(counts);
            };
            let (texture, index) = texture_of(&sample)?;
            match frame {
                Some(frame) => {
                    let result = converter.convert(&frame.texture, frame.content, &texture, index);
                    frame.release();
                    result?;
                }
                None => {
                    if let Some(previous) = last.as_ref() {
                        let (source, source_index) = texture_of(previous)?;
                        copy_surface(gpu, &texture, index, &source, source_index)?;
                    }
                }
            }
            *last = Some(sample.clone());
            counts.took = true;
            match encoder.submit(
                &sample,
                pacer.sample_time(tick),
                pacer.sample_duration(),
                keyframe,
            )? {
                Queued::Submitted | Queued::Held => {
                    counts.frames = 1;
                    counts.repeated = u64::from(!fresh);
                }
                Queued::Replaced => {
                    counts.dropped = 1;
                }
            }
        }
        Engine::Cpu(path) => {
            match frame {
                Some(frame) => {
                    let result = path.convert(converter, &frame.texture, frame.content);
                    frame.release();
                    result?;
                }
                None if !path.has_frame() => return Ok(counts),
                None => {}
            }
            counts.took = true;
            for submitted in path.tick(gpu, tick, keyframe)? {
                match submitted {
                    Submitted::Queued => counts.frames += 1,
                    Submitted::Dropped => counts.dropped += 1,
                }
            }
            if counts.frames > 0 {
                counts.repeated = u64::from(!fresh);
            }
        }
    }
    Ok(counts)
}

fn copy_surface(
    gpu: &Gpu,
    target: &ID3D11Texture2D,
    target_index: u32,
    source: &ID3D11Texture2D,
    source_index: u32,
) -> windows::core::Result<()> {
    // SAFETY: both textures were made on this device, and the indices are valid subresources of each.
    unsafe {
        gpu.context.CopySubresourceRegion(
            target,
            target_index,
            0,
            0,
            0,
            source,
            source_index,
            None,
        );
    };
    match gpu.removed_reason() {
        Some(code) => Err(windows::core::Error::from_hresult(code)),
        None => Ok(()),
    }
}

pub(super) fn finish(running: Running) {
    let Running {
        pipeline,
        capture,
        converter,
    } = running;
    drop(capture);
    drop(converter);
    let Pipeline { gpu, engine, .. } = pipeline;
    match engine {
        Engine::Hardware {
            mut encoder,
            mut packetizer,
            last,
            pool,
        } => {
            drop(last);
            encoder.finish(&mut |out| deliver(&mut packetizer, &out), DRAIN_LIMIT);
            drop(encoder);
            drop(pool);
        }
        Engine::Cpu(mut path) => {
            path.flush(&gpu);
            let CpuPath { encoder, .. } = *path;
            encoder.finish();
        }
    }
    gpu.keep();
}
