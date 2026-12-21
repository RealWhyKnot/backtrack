use std::fs::File;
use std::io;
use std::sync::{Arc, Weak};

use bt_core::media::{PacketInfo, PacketSource, Track};
use bt_num::saturate;

use crate::aligned::AlignedBuf;
use crate::ring::{CHUNK, Layout, SegmentSet};
use crate::sys;
use crate::{Backend, Shared};

pub(crate) struct Snapshot {
    pub(crate) tracks: Vec<Track>,
    pub(crate) infos: Vec<PacketInfo>,
    pub(crate) data: SnapshotData,
}

pub(crate) enum SnapshotData {
    Memory(Vec<Arc<[u8]>>),
    Disk(DiskReader),
}

impl PacketSource for Snapshot {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn packets(&self) -> &[PacketInfo] {
        &self.infos
    }

    fn read(&mut self, index: usize, out: &mut Vec<u8>) -> io::Result<()> {
        let size = u64::from(
            self.infos
                .get(index)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such packet"))?
                .size,
        );
        out.clear();
        match &mut self.data {
            SnapshotData::Memory(data) => out.extend_from_slice(&data[index]),
            SnapshotData::Disk(reader) => reader.read(reader.positions[index], size, out)?,
        }
        Ok(())
    }
}

pub(crate) struct PinGuard {
    pub(crate) shared: Weak<Shared>,
    pub(crate) id: u64,
}

impl Drop for PinGuard {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade()
            && let Backend::Disk(ring) = &mut shared.state.lock().backend
        {
            ring.unpin(self.id);
        }
    }
}

pub(crate) struct DiskReader {
    pub(crate) positions: Vec<u64>,
    pub(crate) tail_start: u64,
    pub(crate) tail: Vec<u8>,
    pub(crate) readers: Vec<Option<File>>,
    pub(crate) window: Option<AlignedBuf>,
    pub(crate) window_start: u64,
    pub(crate) window_len: usize,
    pub(crate) layout: Layout,
    pub(crate) segments: Option<Arc<SegmentSet>>,
    _pin: Option<PinGuard>,
}

impl DiskReader {
    pub(crate) fn new(
        positions: Vec<u64>,
        tail_start: u64,
        tail: Vec<u8>,
        layout: Layout,
        segments: Option<Arc<SegmentSet>>,
        pin: Option<PinGuard>,
    ) -> DiskReader {
        DiskReader {
            positions,
            tail_start,
            tail,
            readers: (0..layout.count).map(|_| None).collect(),
            window: None,
            window_start: 0,
            window_len: 0,
            layout,
            segments,
            _pin: pin,
        }
    }

    fn read(&mut self, pos: u64, len: u64, out: &mut Vec<u8>) -> io::Result<()> {
        out.reserve(saturate::<usize, _>(len));
        let end = pos + len;
        let mut at = pos;
        while at < end {
            if at >= self.tail_start {
                let from = saturate::<usize, _>(at - self.tail_start);
                let to = saturate::<usize, _>(end - self.tail_start);
                let part = self.tail.get(from..to).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::UnexpectedEof, "snapshot tail is short")
                })?;
                out.extend_from_slice(part);
                break;
            }
            let stop = end.min(self.tail_start);
            if at < self.window_start
                || at >= self.window_start + saturate::<u64, _>(self.window_len)
            {
                self.fill_window(at)?;
            }
            let available = (self.window_start + saturate::<u64, _>(self.window_len)).min(stop);
            let window = self
                .window
                .as_ref()
                .map_or(&[][..], super::aligned::AlignedBuf::as_slice);
            out.extend_from_slice(
                &window[saturate::<usize, _>(at - self.window_start)
                    ..saturate::<usize, _>(available - self.window_start)],
            );
            at = available;
        }
        Ok(())
    }

    fn fill_window(&mut self, at: u64) -> io::Result<()> {
        let segments = self
            .segments
            .as_ref()
            .ok_or_else(|| io::Error::other("snapshot has no segment files"))?;
        let (segment, offset) = self.layout.locate(at);
        let aligned = offset - offset % saturate::<u64, _>(self.layout.align);
        let len =
            saturate::<usize, _>(saturate::<u64, _>(CHUNK).min(self.layout.segment - aligned));
        if self.window.is_none() {
            self.window = Some(AlignedBuf::new(CHUNK)?);
        }
        if self.readers[segment].is_none() {
            self.readers[segment] = Some(segments.open_reader(segment)?);
        }
        let (Some(window), Some(file)) = (self.window.as_mut(), self.readers[segment].as_ref())
        else {
            return Err(io::Error::other("snapshot reader is not ready"));
        };
        self.window_len = 0;
        sys::read_exact_at(file, &mut window.as_mut_slice()[..len], aligned)?;
        self.window_start = at - (offset - aligned);
        self.window_len = len;
        Ok(())
    }
}
