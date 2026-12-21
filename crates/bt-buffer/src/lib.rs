mod aligned;
mod index;
mod ring;
mod snapshot;
mod sys;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use bt_core::clock::Hns;
use bt_core::media::{Packet, PacketSource, Track};
use bt_num::saturate;
use parking_lot::Mutex;

use crate::index::{Entry, Index};
use crate::ring::{Append, Layout, Ring, SegmentSet, Writer};
use crate::snapshot::{DiskReader, PinGuard, Snapshot, SnapshotData};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Store {
    Disk { dir: PathBuf, max_bytes: u64 },
    Memory { max_bytes: u64 },
}

impl Store {
    #[must_use]
    pub fn max_bytes(&self) -> u64 {
        match self {
            Store::Disk { max_bytes, .. } | Store::Memory { max_bytes } => *max_bytes,
        }
    }

    #[must_use]
    pub fn same_kind(&self, other: &Store) -> bool {
        matches!(
            (self, other),
            (Store::Disk { .. }, Store::Disk { .. }) | (Store::Memory { .. }, Store::Memory { .. })
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub seconds: f64,
    pub bytes_used: u64,
    pub bytes_reserved: u64,
    pub packets: u64,
    pub dropped_for_space: u64,
    pub writes_pending: usize,
}

pub fn clean_leftovers(dir: &Path) {
    ring::wipe_stale(dir);
}

pub struct ReplayBuffer {
    shared: Arc<Shared>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

pub(crate) struct Shared {
    pub(crate) state: Mutex<State>,
}

pub(crate) struct State {
    index: Index,
    pub(crate) backend: Backend,
    keep: Hns,
    dropped: u64,
    video_gap: bool,
}

pub(crate) enum Backend {
    Memory { max_bytes: u64 },
    Disk(Box<Ring>),
}

impl ReplayBuffer {
    pub fn new(store: Store, keep: Hns) -> io::Result<ReplayBuffer> {
        match store {
            Store::Memory { max_bytes } => Ok(ReplayBuffer {
                shared: Arc::new(Shared {
                    state: Mutex::new(State::new(Backend::Memory { max_bytes }, keep)),
                }),
                writer: Mutex::new(None),
            }),
            Store::Disk { dir, max_bytes } => {
                std::fs::create_dir_all(&dir)?;
                ring::wipe_stale(&dir);
                let layout = Layout::for_max_bytes(max_bytes, sys::sector_size(&dir)?)?;
                let stem = ring::instance_stem();
                let set =
                    Arc::new(SegmentSet::create(&dir, &stem, 0, layout).map_err(|error| {
                        io::Error::new(
                            error.kind(),
                            format!(
                                "Couldn't set aside {} MB for the replay buffer: {error}",
                                layout.ring() >> 20
                            ),
                        )
                    })?);
                let (tx, rx) = mpsc::channel();
                let buffers = layout.buffers_for(max_bytes, keep);
                let shared = Arc::new(Shared {
                    state: Mutex::new(State::new(
                        Backend::Disk(Box::new(Ring::new(layout, Arc::clone(&set), tx, buffers))),
                        keep,
                    )),
                });
                let writer = Writer {
                    dir,
                    stem,
                    layout,
                    set: Some(set),
                    generation: 0,
                };
                let thread_shared = Arc::clone(&shared);
                let handle = std::thread::Builder::new()
                    .name("bt-buffer-writer".into())
                    .spawn(move || writer.run(&thread_shared, &rx))?;
                Ok(ReplayBuffer {
                    shared,
                    writer: Mutex::new(Some(handle)),
                })
            }
        }
    }

    pub fn set_track(&self, track: Track) {
        let mut state = self.shared.state.lock();
        if let Err(error) = state.index.set_track(track) {
            tracing::warn!("replay buffer ignored a track: {error}");
        }
    }

    pub fn push(&self, packet: Packet) -> io::Result<()> {
        self.shared.state.lock().push(packet)
    }

    pub fn snapshot(&self, seconds: f64) -> io::Result<Box<dyn PacketSource>> {
        let mut state = self.shared.state.lock();
        let State { index, backend, .. } = &mut *state;
        let selection = index.select(seconds).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Nothing is in the replay buffer yet. Try again in a few seconds.",
            )
        })?;
        let data = match backend {
            Backend::Memory { .. } => SnapshotData::Memory(
                selection
                    .picks
                    .iter()
                    .filter_map(|&pick| index.data(pick).cloned())
                    .collect(),
            ),
            Backend::Disk(ring) => {
                ring.check()?;
                let positions: Vec<u64> = selection
                    .picks
                    .iter()
                    .map(|&pick| index.entry(pick).pos)
                    .collect();
                let first = positions.iter().copied().min().unwrap_or(ring.durable);
                let tail_start = ring.durable.max(first);
                let tail = ring.tail(tail_start);
                let on_disk = first < ring.durable;
                let pin = on_disk.then(|| PinGuard {
                    shared: Arc::downgrade(&self.shared),
                    id: ring.pin(first),
                });
                let segments = if on_disk { ring.segments.clone() } else { None };
                SnapshotData::Disk(DiskReader::new(
                    positions,
                    tail_start,
                    tail,
                    ring.layout,
                    segments,
                    pin,
                ))
            }
        };
        drop(state);
        Ok(Box::new(Snapshot {
            tracks: selection.tracks,
            infos: selection.infos,
            data,
        }))
    }

    pub fn stats(&self) -> Stats {
        let state = self.shared.state.lock();
        Stats {
            seconds: state.index.seconds(),
            bytes_used: state.index.bytes(),
            bytes_reserved: match &state.backend {
                Backend::Memory { max_bytes } => *max_bytes,
                Backend::Disk(ring) => ring.reserved_bytes(),
            },
            packets: saturate::<u64, _>(state.index.packets()),
            dropped_for_space: state.dropped,
            writes_pending: match &state.backend {
                Backend::Memory { .. } => 0,
                Backend::Disk(ring) => ring.writes_pending(),
            },
        }
    }

    pub fn index_bytes(&self) -> usize {
        self.shared.state.lock().index.heap_bytes()
    }

    pub fn segment_files(&self) -> Vec<PathBuf> {
        let state = self.shared.state.lock();
        match &state.backend {
            Backend::Disk(ring) => ring
                .segments
                .as_ref()
                .map(|segments| segments.paths().to_vec())
                .unwrap_or_default(),
            Backend::Memory { .. } => Vec::new(),
        }
    }

    pub fn trim_front(&self, seconds: f64, max_bytes: u64) {
        let mut state = self.shared.state.lock();
        while (state.index.seconds() > seconds || state.index.bytes() > max_bytes)
            && state.index.drop_oldest_gop()
        {}
    }

    pub fn shared_packets(&self) -> Option<Vec<Packet>> {
        let state = self.shared.state.lock();
        if !matches!(state.backend, Backend::Memory { .. }) {
            return None;
        }
        let Some(selection) = state.index.select(f64::INFINITY) else {
            return Some(Vec::new());
        };
        let packets = selection
            .picks
            .iter()
            .zip(&selection.infos)
            .filter_map(|(&pick, info)| {
                state.index.data(pick).map(|data| Packet {
                    track: info.track,
                    pts: info.pts,
                    dts: info.dts,
                    duration: info.duration,
                    keyframe: info.keyframe,
                    data: Arc::clone(data),
                })
            })
            .collect();
        drop(state);
        Some(packets)
    }

    pub fn clear(&self) {
        let mut state = self.shared.state.lock();
        state.index.release();
        state.video_gap = false;
        if let Backend::Disk(ring) = &mut state.backend {
            ring.clear();
        }
    }
}

impl Drop for ReplayBuffer {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state.lock();
            state.index.release();
            if let Backend::Disk(ring) = &mut state.backend {
                ring.clear();
                ring.stop();
            }
        }
        if let Some(handle) = self.writer.lock().take() {
            let _ = handle.join();
        }
    }
}

impl State {
    fn new(backend: Backend, keep: Hns) -> State {
        State {
            index: Index::new(),
            backend,
            keep,
            dropped: 0,
            video_gap: false,
        }
    }

    fn push(&mut self, packet: Packet) -> io::Result<()> {
        let slot = self.index.slot_of(packet.track).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("packet for track {} before its track was set", packet.track),
            )
        })?;
        let is_video = self.index.is_video(slot);
        let cts = packet
            .pts
            .checked_sub(packet.dts)
            .and_then(|delta| i32::try_from(delta).ok());
        let len = u32::try_from(packet.data.len()).ok();
        let (Some(cts), Some(len)) = (cts, len) else {
            self.video_gap |= is_video;
            let reason = match cts {
                None => "pts is too far from dts",
                Some(_) => "packet is too large",
            };
            return Err(io::Error::new(io::ErrorKind::InvalidInput, reason));
        };
        if is_video && self.video_gap && !packet.keyframe {
            self.dropped += 1;
            return Ok(());
        }
        let video_keyframe = is_video && packet.keyframe;
        let stored = match &mut self.backend {
            Backend::Memory { max_bytes } => {
                make_room(&mut self.index, *max_bytes, u64::from(len), video_keyframe).then_some(0)
            }
            Backend::Disk(ring) => match ring.append(&packet.data, &mut self.index)? {
                Append::Stored(pos) => Some(pos),
                Append::NoRoom => None,
            },
        };
        let Some(pos) = stored else {
            self.dropped += 1;
            if is_video {
                self.video_gap = true;
            }
            return Ok(());
        };
        if is_video {
            self.video_gap = false;
        }
        let entry = Entry {
            pos,
            dts: packet.dts,
            cts,
            len,
            duration: packet.duration,
            slot,
            keyframe: packet.keyframe,
        };
        let data = matches!(self.backend, Backend::Memory { .. }).then_some(packet.data);
        self.index.push(entry, data);
        if is_video {
            self.index.trim_to(self.keep);
        }
        Ok(())
    }
}

fn make_room(index: &mut Index, max_bytes: u64, len: u64, video_keyframe: bool) -> bool {
    if len > max_bytes {
        return false;
    }
    while index.bytes() + len > max_bytes {
        if !index.drop_oldest_gop() {
            if !video_keyframe {
                return false;
            }
            index.clear_entries();
        }
    }
    true
}
