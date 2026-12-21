use std::collections::VecDeque;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};

use bt_core::clock::Hns;
use bt_num::saturate;

use crate::aligned::{AlignedBuf, PAGE};
use crate::index::Index;
use crate::sys;
use crate::{Backend, Shared};

pub(crate) const CHUNK: usize = 1 << 20;
pub(crate) const MIN_BUFFERS: usize = 4;
const MAX_IN_FLIGHT: u64 = 32 << 20;
const STALL_SECONDS: u64 = 6;
const MAX_SEGMENT: u64 = 64 << 20;
const MIN_RING: u64 = 8 << 20;
const FILE_PREFIX: &str = "replay-";
const FILE_SUFFIX: &str = ".seg";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) segment: u64,
    pub(crate) count: u64,
    pub(crate) align: usize,
}

impl Layout {
    pub(crate) fn for_max_bytes(max_bytes: u64, sector: usize) -> io::Result<Layout> {
        let align = sector.max(PAGE);
        if !align.is_power_of_two() || !CHUNK.is_multiple_of(align) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "The buffer drive uses {sector} byte sectors, which aren't supported. Pick another folder or use memory."
                ),
            ));
        }
        let chunk = saturate::<u64, _>(CHUNK);
        let total = max_bytes.max(MIN_RING);
        let segment = (total.div_ceil(8).div_ceil(chunk) * chunk).clamp(chunk, MAX_SEGMENT);
        let count = total.div_ceil(segment).max(2);
        Ok(Layout {
            segment,
            count,
            align,
        })
    }

    pub(crate) fn ring(&self) -> u64 {
        self.segment * self.count
    }

    pub(crate) fn locate(&self, pos: u64) -> (usize, u64) {
        let physical = pos % self.ring();
        (
            saturate::<usize, _>(physical / self.segment),
            physical % self.segment,
        )
    }

    pub(crate) fn buffers_for(&self, max_bytes: u64, keep: Hns) -> usize {
        let keep_seconds = ((keep.0 / Hns::PER_SECOND).max(1)).cast_unsigned();
        let per_second = max_bytes / keep_seconds;
        let wanted = per_second
            .saturating_mul(STALL_SECONDS)
            .div_ceil(saturate::<u64, _>(CHUNK));
        let cap =
            (MAX_IN_FLIGHT.min(self.ring() / 4) / saturate::<u64, _>(CHUNK))
                .max(saturate::<u64, _>(MIN_BUFFERS));
        saturate::<usize, _>(wanted.clamp(saturate::<u64, _>(MIN_BUFFERS), cap))
    }
}

pub(crate) struct SegmentSet {
    files: Vec<File>,
    paths: Vec<PathBuf>,
    pub(crate) layout: Layout,
}

impl SegmentSet {
    pub(crate) fn create(
        dir: &Path,
        stem: &str,
        generation: u64,
        layout: Layout,
    ) -> io::Result<SegmentSet> {
        let mut set = SegmentSet {
            files: Vec::with_capacity(saturate::<usize, _>(layout.count)),
            paths: Vec::with_capacity(saturate::<usize, _>(layout.count)),
            layout,
        };
        for segment_index in 0..layout.count {
            let path = dir.join(format!(
                "{FILE_PREFIX}{stem}-{generation}-{segment_index}{FILE_SUFFIX}"
            ));
            let file = sys::create_segment(&path, layout.segment)?;
            set.files.push(file);
            set.paths.push(path);
        }
        Ok(set)
    }

    fn write_chunk(&self, pos: u64, data: &[u8]) -> io::Result<()> {
        let (segment, offset) = self.layout.locate(pos);
        sys::write_all_at(&self.files[segment], data, offset)
    }

    pub(crate) fn open_reader(&self, segment: usize) -> io::Result<File> {
        sys::open_reader(&self.paths[segment])
    }

    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

impl Drop for SegmentSet {
    fn drop(&mut self) {
        self.files.clear();
        for path in &self.paths {
            if let Err(error) = fs::remove_file(path) {
                tracing::warn!("couldn't delete buffer segment {}: {error}", path.display());
            }
        }
    }
}

pub(crate) fn wipe_stale(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with(FILE_PREFIX) || !name.ends_with(FILE_SUFFIX) {
            continue;
        }
        let path = entry.path();
        if sys::is_unused(&path)
            && let Err(error) = fs::remove_file(&path)
        {
            tracing::warn!(
                "couldn't delete old buffer segment {}: {error}",
                path.display()
            );
        }
    }
}

pub(crate) fn instance_stem() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

pub(crate) enum WriterMsg {
    Write {
        generation: u64,
        pos: u64,
        buf: Arc<AlignedBuf>,
    },
    Clear {
        generation: u64,
    },
    Stop,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pin {
    pub(crate) id: u64,
    pub(crate) generation: u64,
    pub(crate) start: u64,
}

pub(crate) struct Ring {
    pub(crate) layout: Layout,
    pub(crate) generation: u64,
    write_pos: u64,
    current: Option<AlignedBuf>,
    pending: VecDeque<(u64, Arc<AlignedBuf>)>,
    pub(crate) durable: u64,
    free: Vec<AlignedBuf>,
    allocated: usize,
    max_buffers: usize,
    pub(crate) segments: Option<Arc<SegmentSet>>,
    pins: Vec<Pin>,
    next_pin: u64,
    error: Option<String>,
    tx: Sender<WriterMsg>,
}

pub(crate) enum Append {
    Stored(u64),
    NoRoom,
}

impl Ring {
    pub(crate) fn new(
        layout: Layout,
        segments: Arc<SegmentSet>,
        tx: Sender<WriterMsg>,
        max_buffers: usize,
    ) -> Ring {
        Ring {
            layout,
            generation: 0,
            write_pos: 0,
            current: None,
            pending: VecDeque::new(),
            durable: 0,
            free: Vec::new(),
            allocated: 0,
            max_buffers: max_buffers.max(MIN_BUFFERS),
            segments: Some(segments),
            pins: Vec::new(),
            next_pin: 0,
            error: None,
            tx,
        }
    }

    pub(crate) fn reserved_bytes(&self) -> u64 {
        let files = if self.segments.is_some() {
            self.layout.ring()
        } else {
            0
        };
        files + saturate::<u64, _>(self.allocated * CHUNK)
    }

    pub(crate) fn writes_pending(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn check(&self) -> io::Result<()> {
        match &self.error {
            Some(message) => Err(io::Error::other(message.clone())),
            None => Ok(()),
        }
    }

    fn min_pin(&self) -> u64 {
        self.pins
            .iter()
            .filter(|pin| pin.generation == self.generation)
            .map(|pin| pin.start)
            .min()
            .unwrap_or(u64::MAX)
    }

    pub(crate) fn append(&mut self, data: &[u8], index: &mut Index) -> io::Result<Append> {
        self.check()?;
        let chunk = saturate::<u64, _>(CHUNK);
        let start = self.write_pos;
        let len = saturate::<u64, _>(data.len());
        if len > self.layout.ring() / 2 {
            return Ok(Append::NoRoom);
        }
        let first_new = if self.current.is_some() {
            start - start % chunk + chunk
        } else {
            start
        };
        let last_needed = if len == 0 {
            None
        } else {
            Some((start + len - 1) / chunk * chunk).filter(|last| *last >= first_new)
        };
        if let Some(last) = last_needed {
            let needed = saturate::<usize, _>((last - first_new) / chunk + 1);
            if needed > self.free.len() + self.max_buffers.saturating_sub(self.allocated) {
                return Ok(Append::NoRoom);
            }
            let overwrite_end = (last + chunk).saturating_sub(self.layout.ring());
            if overwrite_end > 0 {
                if self.min_pin() < overwrite_end {
                    return Ok(Append::NoRoom);
                }
                index.evict_below(overwrite_end);
            }
        }
        let mut rest = data;
        while !rest.is_empty() {
            if self.current.is_none() {
                self.current = Some(self.take_buffer()?);
            }
            let offset = saturate::<usize, _>(self.write_pos % chunk);
            let write_len = (CHUNK - offset).min(rest.len());
            if let Some(buf) = self.current.as_mut() {
                buf.as_mut_slice()[offset..offset + write_len].copy_from_slice(&rest[..write_len]);
            }
            self.write_pos += saturate::<u64, _>(write_len);
            rest = &rest[write_len..];
            if self.write_pos.is_multiple_of(chunk) {
                self.ship()?;
            }
        }
        Ok(Append::Stored(start))
    }

    fn take_buffer(&mut self) -> io::Result<AlignedBuf> {
        if let Some(buf) = self.free.pop() {
            return Ok(buf);
        }
        let buf = AlignedBuf::new(CHUNK)?;
        self.allocated += 1;
        Ok(buf)
    }

    fn ship(&mut self) -> io::Result<()> {
        let Some(buf) = self.current.take() else {
            return Ok(());
        };
        let pos = self.write_pos - saturate::<u64, _>(CHUNK);
        let buf = Arc::new(buf);
        self.pending.push_back((pos, Arc::clone(&buf)));
        self.tx
            .send(WriterMsg::Write {
                generation: self.generation,
                pos,
                buf,
            })
            .map_err(|error| {
                tracing::debug!("queue a disk write: {error}");
                io::Error::other("The replay buffer's disk writer stopped.")
            })
    }

    pub(crate) fn complete(
        &mut self,
        generation: u64,
        pos: u64,
        buf: Arc<AlignedBuf>,
        result: io::Result<Arc<SegmentSet>>,
    ) {
        if generation != self.generation {
            drop(buf);
            self.allocated = self.allocated.saturating_sub(1);
            return;
        }
        if self
            .pending
            .front()
            .is_some_and(|(pending_pos, _)| *pending_pos == pos)
        {
            self.pending.pop_front();
        }
        match result {
            Ok(set) => {
                self.durable = pos + saturate::<u64, _>(CHUNK);
                if self.segments.is_none() {
                    self.segments = Some(set);
                }
            }
            Err(error) => {
                tracing::error!("replay buffer write failed: {error}");
                self.error = Some(format!("Couldn't write the replay buffer to disk: {error}"));
            }
        }
        match Arc::try_unwrap(buf) {
            Ok(buf) => self.free.push(buf),
            Err(_) => self.allocated = self.allocated.saturating_sub(1),
        }
    }

    pub(crate) fn tail(&self, from: u64) -> Vec<u8> {
        let mut tail =
            Vec::with_capacity(saturate::<usize, _>(self.write_pos.saturating_sub(from)));
        for (pos, buf) in &self.pending {
            let end = pos + saturate::<u64, _>(CHUNK);
            if end <= from {
                continue;
            }
            let skip = saturate::<usize, _>(from.saturating_sub(*pos));
            tail.extend_from_slice(&buf.as_slice()[skip..CHUNK]);
        }
        if let Some(buf) = &self.current {
            let start = self.write_pos - self.write_pos % saturate::<u64, _>(CHUNK);
            let skip = saturate::<usize, _>(from.saturating_sub(start));
            let used = saturate::<usize, _>(self.write_pos - start);
            if skip < used {
                tail.extend_from_slice(&buf.as_slice()[skip..used]);
            }
        }
        tail
    }

    pub(crate) fn pin(&mut self, start: u64) -> u64 {
        let id = self.next_pin;
        self.next_pin += 1;
        self.pins.push(Pin {
            id,
            generation: self.generation,
            start,
        });
        id
    }

    pub(crate) fn unpin(&mut self, id: u64) {
        self.pins.retain(|pin| pin.id != id);
    }

    pub(crate) fn clear(&mut self) {
        self.generation += 1;
        self.write_pos = 0;
        self.durable = 0;
        if self.current.take().is_some() {
            self.allocated -= 1;
        }
        self.allocated -= self.free.len();
        self.free = Vec::new();
        self.pending = VecDeque::new();
        self.segments = None;
        self.error = None;
        let _ = self.tx.send(WriterMsg::Clear {
            generation: self.generation,
        });
    }

    pub(crate) fn stop(&self) {
        let _ = self.tx.send(WriterMsg::Stop);
    }
}

pub(crate) struct Writer {
    pub(crate) dir: PathBuf,
    pub(crate) stem: String,
    pub(crate) layout: Layout,
    pub(crate) set: Option<Arc<SegmentSet>>,
    pub(crate) generation: u64,
}

impl Writer {
    pub(crate) fn run(mut self, shared: &Arc<Shared>, rx: &Receiver<WriterMsg>) {
        while let Ok(msg) = rx.recv() {
            match msg {
                WriterMsg::Write {
                    generation,
                    pos,
                    buf,
                } => {
                    let result = self.write(generation, pos, &buf);
                    let mut state = shared.state.lock();
                    if let Backend::Disk(ring) = &mut state.backend {
                        ring.complete(generation, pos, buf, result);
                    }
                }
                WriterMsg::Clear { generation } => {
                    self.set = None;
                    self.generation = generation;
                }
                WriterMsg::Stop => break,
            }
        }
    }

    fn write(
        &mut self,
        generation: u64,
        pos: u64,
        buf: &AlignedBuf,
    ) -> io::Result<Arc<SegmentSet>> {
        if generation < self.generation {
            return Err(io::Error::other("stale generation"));
        }
        let set = match &self.set {
            Some(set) if generation == self.generation => Arc::clone(set),
            _ => {
                self.set = None;
                let set = Arc::new(SegmentSet::create(
                    &self.dir,
                    &self.stem,
                    generation,
                    self.layout,
                )?);
                self.generation = generation;
                self.set = Some(Arc::clone(&set));
                set
            }
        };
        set.write_chunk(pos, buf.as_slice())?;
        Ok(set)
    }
}
