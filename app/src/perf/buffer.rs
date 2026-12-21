use std::cell::Cell;

use bt_buffer::{Stats, Store};
use bt_core::clock::Hns;
use bt_core::media::{Packet, PacketSource, Track};
use bt_num::saturate;
use bt_recorder::{Buffer, BufferBackend};

use super::Probe;

pub(super) struct PerfBuffers {
    pub(super) inner: Box<dyn BufferBackend>,
    pub(super) probe: Probe,
}

impl BufferBackend for PerfBuffers {
    fn open(&self, store: Store, keep: Hns) -> std::io::Result<Box<dyn Buffer>> {
        let inner = self.inner.open(store.clone(), keep)?;
        let id = self.probe.buffer_opened(&store, keep);
        Ok(Box::new(PerfBuffer {
            inner,
            probe: self.probe.clone(),
            id,
            dropped: Cell::new(0),
        }))
    }
}

struct PerfBuffer {
    inner: Box<dyn Buffer>,
    probe: Probe,
    id: u64,
    dropped: Cell<u64>,
}

impl Buffer for PerfBuffer {
    fn set_track(&self, track: Track) {
        self.inner.set_track(track);
    }

    fn push(&self, packet: Packet) -> std::io::Result<()> {
        let bytes = saturate::<u64, _>(packet.data.len());
        let keyframe = packet.keyframe.then_some((packet.track, packet.pts));
        self.inner.push(packet)?;
        let dropped = self.inner.stats().dropped_for_space;
        if self.dropped.replace(dropped) == dropped {
            self.probe.buffer_pushed(self.id, bytes, keyframe);
        }
        Ok(())
    }

    fn snapshot(&self, seconds: f64) -> std::io::Result<Box<dyn PacketSource>> {
        self.inner.snapshot(seconds)
    }

    fn stats(&self) -> Stats {
        let stats = self.inner.stats();
        self.probe.buffer_stats(self.id, &stats);
        stats
    }

    fn clear(&self) {
        self.inner.clear();
        self.probe.buffer_cleared(self.id);
    }

    fn trim_front(&self, seconds: f64, max_bytes: u64) {
        self.inner.trim_front(seconds, max_bytes);
    }

    fn shared_packets(&self) -> Option<Vec<Packet>> {
        self.inner.shared_packets()
    }
}

impl Drop for PerfBuffer {
    fn drop(&mut self) {
        self.probe.buffer_released(self.id);
    }
}
