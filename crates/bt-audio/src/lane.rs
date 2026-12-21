use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use bt_num::saturate;
use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;

pub(crate) const BLOCK_FRAMES: usize = 1024;
const MAX_HELD_FRAMES: usize = 48_000 * 4;

#[derive(Clone)]
pub(crate) struct Doorbell {
    sender: Sender<()>,
}

impl Doorbell {
    pub(crate) fn new() -> (Doorbell, Receiver<()>) {
        let (sender, receiver) = crossbeam_channel::bounded(1);
        (Doorbell { sender }, receiver)
    }

    pub(crate) fn ring(&self) {
        let _ = self.sender.try_send(());
    }
}

struct Held {
    start: i64,
    frames: VecDeque<[f32; 2]>,
    rung_block: i64,
}

pub(crate) struct Lane {
    origin: i64,
    held: Mutex<Held>,
    silence_frames: AtomicU64,
    dropped_frames: AtomicU64,
    closed: AtomicBool,
    doorbell: Doorbell,
}

impl Lane {
    pub(crate) fn new(origin: i64, doorbell: Doorbell) -> Lane {
        Lane {
            origin,
            held: Mutex::new(Held {
                start: origin,
                frames: VecDeque::with_capacity(BLOCK_FRAMES * 8),
                rung_block: 0,
            }),
            silence_frames: AtomicU64::new(0),
            dropped_frames: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            doorbell,
        }
    }

    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.doorbell.ring();
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn origin(&self) -> i64 {
        self.origin
    }

    pub(crate) fn write(&self, frames: &[[f32; 2]]) {
        if frames.is_empty() {
            return;
        }
        let mut held = self.held.lock();
        held.frames.extend(frames.iter().copied());
        self.trim(&mut held);
        let ring = self.crossed_block(&mut held);
        drop(held);
        if ring {
            self.doorbell.ring();
        }
    }

    pub(crate) fn write_silence(&self, count: usize) {
        if count == 0 {
            return;
        }
        self.silence_frames
            .fetch_add(saturate::<u64, _>(count), Ordering::Relaxed);
        let mut held = self.held.lock();
        held.frames.extend(std::iter::repeat_n([0.0, 0.0], count));
        self.trim(&mut held);
        let ring = self.crossed_block(&mut held);
        drop(held);
        if ring {
            self.doorbell.ring();
        }
    }

    pub(crate) fn end(&self) -> i64 {
        let held = self.held.lock();
        held.start + saturate::<i64, _>(held.frames.len())
    }

    pub(crate) fn read_block(&self, from: i64, out: &mut [f32]) {
        let wanted = out.len() / 2;
        let mut held = self.held.lock();
        let skip_before =
            saturate::<usize, _>((held.start - from).clamp(0, saturate::<i64, _>(wanted)));
        out[..skip_before * 2].fill(0.0);
        let stale = saturate::<usize, _>((from - held.start).max(0));
        let stale = stale.min(held.frames.len());
        held.frames.drain(..stale);
        held.start += saturate::<i64, _>(stale);
        let available = (wanted - skip_before).min(held.frames.len());
        for (slot, frame) in out[skip_before * 2..]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(held.frames.drain(..available))
        {
            *slot = frame;
        }
        held.start += saturate::<i64, _>(available);
        drop(held);
        out[(skip_before + available) * 2..].fill(0.0);
    }

    pub(crate) fn silence_frames(&self) -> u64 {
        self.silence_frames.load(Ordering::Relaxed)
    }

    pub(crate) fn dropped_frames(&self) -> u64 {
        self.dropped_frames.load(Ordering::Relaxed)
    }

    fn trim(&self, held: &mut Held) {
        let excess = held.frames.len().saturating_sub(MAX_HELD_FRAMES);
        if excess > 0 {
            held.frames.drain(..excess);
            held.start += saturate::<i64, _>(excess);
            self.dropped_frames
                .fetch_add(saturate::<u64, _>(excess), Ordering::Relaxed);
        }
    }

    fn crossed_block(&self, held: &mut Held) -> bool {
        let block = (held.start + saturate::<i64, _>(held.frames.len()) - self.origin)
            / saturate::<i64, _>(BLOCK_FRAMES);
        if block > held.rung_block {
            held.rung_block = block;
            true
        } else {
            false
        }
    }
}
