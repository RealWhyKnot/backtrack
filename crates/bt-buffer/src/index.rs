use std::collections::VecDeque;
use std::io;
use std::sync::Arc;

use bt_core::clock::Hns;
use bt_core::media::{PacketInfo, Track};
use bt_num::saturate;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) pos: u64,
    pub(crate) dts: i64,
    pub(crate) cts: i32,
    pub(crate) len: u32,
    pub(crate) duration: u32,
    pub(crate) slot: u8,
    pub(crate) keyframe: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TrackChange {
    Same,
    Added,
    NewStretch,
}

pub(crate) struct Selection {
    pub(crate) tracks: Vec<Track>,
    pub(crate) infos: Vec<PacketInfo>,
    pub(crate) picks: Vec<usize>,
}

pub(crate) struct Index {
    tracks: Vec<Track>,
    video_slot: Option<u8>,
    entries: VecDeque<Entry>,
    data: VecDeque<Arc<[u8]>>,
    keyframes: VecDeque<(u64, i64)>,
    first_seq: u64,
    video_end: i64,
    bytes: u64,
}

impl Index {
    pub(crate) fn new() -> Index {
        Index {
            tracks: Vec::new(),
            video_slot: None,
            entries: VecDeque::new(),
            data: VecDeque::new(),
            keyframes: VecDeque::new(),
            first_seq: 0,
            video_end: i64::MIN,
            bytes: 0,
        }
    }

    pub(crate) fn set_track(&mut self, track: Track) -> io::Result<TrackChange> {
        if let Some(slot) = self
            .tracks
            .iter()
            .position(|existing| existing.id == track.id)
        {
            if self.tracks[slot] == track {
                return Ok(TrackChange::Same);
            }
            let is_video = track.is_video();
            self.tracks[slot] = track;
            if is_video {
                self.video_slot = Some(saturate::<u8, _>(slot));
            } else if self.video_slot == Some(saturate::<u8, _>(slot)) {
                self.video_slot = None;
            }
            self.clear_entries();
            return Ok(TrackChange::NewStretch);
        }
        if self.tracks.len() > saturate::<usize, _>(u8::MAX) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "too many tracks for one replay buffer",
            ));
        }
        let slot = saturate::<u8, _>(self.tracks.len());
        let replaces_video = track.is_video() && self.video_slot.is_some();
        if track.is_video() {
            self.video_slot = Some(slot);
        }
        self.tracks.push(track);
        if replaces_video {
            self.clear_entries();
            return Ok(TrackChange::NewStretch);
        }
        Ok(TrackChange::Added)
    }

    pub(crate) fn slot_of(&self, track_id: u32) -> Option<u8> {
        self.tracks
            .iter()
            .position(|track| track.id == track_id)
            .map(saturate::<u8, _>)
    }

    pub(crate) fn is_video(&self, slot: u8) -> bool {
        self.video_slot == Some(slot)
    }

    pub(crate) fn packets(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn entry(&self, idx: usize) -> &Entry {
        &self.entries[idx]
    }

    pub(crate) fn data(&self, idx: usize) -> Option<&Arc<[u8]>> {
        self.data.get(idx)
    }

    pub(crate) fn seconds(&self) -> f64 {
        match self.keyframes.front() {
            Some(&(_, start)) if self.video_end > start => {
                Hns(self.video_end - start).as_secs_f64()
            }
            _ => 0.0,
        }
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.entries.capacity() * size_of::<Entry>()
            + self.data.capacity() * size_of::<Arc<[u8]>>()
            + self.keyframes.capacity() * size_of::<(u64, i64)>()
            + self.tracks.capacity() * size_of::<Track>()
    }

    fn time(&self, entry: &Entry) -> i64 {
        let timescale = self.tracks[saturate::<usize, _>(entry.slot)]
            .timescale()
            .max(1);
        Hns::from_timescale(entry.dts + i64::from(entry.cts), timescale).0
    }

    fn end_time(&self, entry: &Entry) -> i64 {
        let timescale = self.tracks[saturate::<usize, _>(entry.slot)]
            .timescale()
            .max(1);
        Hns::from_timescale(
            entry.dts + i64::from(entry.cts) + i64::from(entry.duration),
            timescale,
        )
        .0
    }

    pub(crate) fn push(&mut self, entry: Entry, data: Option<Arc<[u8]>>) {
        let seq = self.first_seq + saturate::<u64, _>(self.entries.len());
        if self.is_video(entry.slot) {
            let time = self.time(&entry);
            if entry.keyframe {
                self.keyframes.push_back((seq, time));
            }
            self.video_end = self.video_end.max(self.end_time(&entry));
        }
        self.bytes += u64::from(entry.len);
        self.entries.push_back(entry);
        if let Some(data) = data {
            self.data.push_back(data);
        }
    }

    pub(crate) fn trim_to(&mut self, keep: Hns) {
        while self.keyframes.len() >= 2 {
            let (seq, time) = self.keyframes[1];
            if self.video_end - time < keep.0 {
                break;
            }
            self.drop_before(seq, time);
        }
    }

    fn drop_before(&mut self, seq: u64, time: i64) {
        while let Some(front) = self.entries.front() {
            let stale = if self.is_video(front.slot) {
                self.first_seq < seq
            } else {
                self.time(front) < time
            };
            if !stale {
                break;
            }
            self.pop_front();
        }
        while self
            .keyframes
            .front()
            .is_some_and(|keyframe| keyframe.0 < seq)
        {
            self.keyframes.pop_front();
        }
    }

    fn pop_front(&mut self) {
        if let Some(entry) = self.entries.pop_front() {
            self.bytes -= u64::from(entry.len);
            self.first_seq += 1;
            self.data.pop_front();
        }
    }

    pub(crate) fn drop_oldest_gop(&mut self) -> bool {
        if self.entries.is_empty() {
            return false;
        }
        if let Some(&(seq, time)) = self.keyframes.front()
            && self.first_seq < seq
        {
            let before = self.entries.len();
            self.drop_before(seq, time);
            if self.entries.len() < before {
                return true;
            }
        }
        if self.keyframes.len() >= 2 {
            let (seq, time) = self.keyframes[1];
            self.drop_before(seq, time);
            return true;
        }
        false
    }

    pub(crate) fn evict_below(&mut self, limit: u64) {
        let mut evicted = false;
        while self.entries.front().is_some_and(|entry| entry.pos < limit) {
            self.pop_front();
            evicted = true;
        }
        if !evicted {
            return;
        }
        while self
            .keyframes
            .front()
            .is_some_and(|keyframe| keyframe.0 < self.first_seq)
        {
            self.keyframes.pop_front();
        }
        match self.keyframes.front() {
            Some(&(seq, time)) => self.drop_before(seq, time),
            None => self.clear_entries(),
        }
    }

    pub(crate) fn clear_entries(&mut self) {
        self.first_seq += saturate::<u64, _>(self.entries.len());
        self.entries.clear();
        self.data.clear();
        self.keyframes.clear();
        self.video_end = i64::MIN;
        self.bytes = 0;
    }

    pub(crate) fn release(&mut self) {
        self.clear_entries();
        self.entries.shrink_to_fit();
        self.data.shrink_to_fit();
        self.keyframes.shrink_to_fit();
    }

    pub(crate) fn select(&self, seconds: f64) -> Option<Selection> {
        let first = *self.keyframes.front()?;
        let target = if seconds.is_finite() {
            self.video_end
                .saturating_sub(Hns::from_secs_f64(seconds.max(0.0)).0)
        } else {
            i64::MIN
        };
        let (start_seq, start_time) = self
            .keyframes
            .iter()
            .rev()
            .find(|keyframe| keyframe.1 <= target)
            .copied()
            .unwrap_or(first);
        let end_time = self.video_end;
        let mut used = vec![false; self.tracks.len()];
        let mut infos = Vec::new();
        let mut picks = Vec::new();
        for (idx, entry) in self.entries.iter().enumerate() {
            let keep = if self.is_video(entry.slot) {
                self.first_seq + saturate::<u64, _>(idx) >= start_seq
            } else {
                let time = self.time(entry);
                time >= start_time && time < end_time
            };
            if !keep {
                continue;
            }
            used[saturate::<usize, _>(entry.slot)] = true;
            picks.push(idx);
            infos.push(PacketInfo {
                track: self.tracks[saturate::<usize, _>(entry.slot)].id,
                pts: entry.dts + i64::from(entry.cts),
                dts: entry.dts,
                duration: entry.duration,
                keyframe: entry.keyframe,
                size: entry.len,
            });
        }
        let mut tracks: Vec<Track> = self
            .tracks
            .iter()
            .zip(used)
            .filter(|(_, used)| *used)
            .map(|(track, _)| track.clone())
            .collect();
        tracks.sort_by_key(|track| (!track.is_video(), track.id));
        Some(Selection {
            tracks,
            infos,
            picks,
        })
    }
}
