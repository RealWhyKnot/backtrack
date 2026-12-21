use std::io;

use bt_core::media::{PacketInfo, Track};
use bt_num::{int_to_f64, saturate};

use crate::MuxOptions;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub(crate) packet: u32,
    pub(crate) dts: i64,
    pub(crate) pts: i64,
    pub(crate) size: u32,
    pub(crate) duration: u32,
    pub(crate) keyframe: bool,
}

pub(crate) struct TrackPlan {
    pub(crate) track: Track,
    pub(crate) samples: Vec<Sample>,
}

pub(crate) struct Plan {
    pub(crate) tracks: Vec<TrackPlan>,
    pub(crate) zero: (i64, u32),
}

fn input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn secs(value: i64, timescale: u32) -> f64 {
    int_to_f64(value) / f64::from(timescale.max(1))
}

fn track_samples(track: &Track, list: &[u32], packets: &[PacketInfo]) -> io::Result<Vec<Sample>> {
    let mut samples: Vec<Sample> = Vec::with_capacity(list.len());
    for &idx in list {
        let pkt = &packets[saturate::<usize, _>(idx)];
        if let Some(prev) = samples.last().map(|sample| sample.dts)
            && pkt.dts < prev
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Track {} has timestamps that go backwards.", track.id),
            ));
        }
        samples.push(Sample {
            packet: idx,
            dts: pkt.dts,
            pts: pkt.pts,
            size: pkt.size,
            duration: pkt.duration,
            keyframe: pkt.keyframe,
        });
    }
    Ok(samples)
}

pub(crate) fn build(
    tracks: &[Track],
    packets: &[PacketInfo],
    options: &MuxOptions,
) -> io::Result<Plan> {
    if tracks.iter().any(|track| track.timescale() == 0) {
        return Err(input("A track has no timescale."));
    }
    if u32::try_from(packets.len()).is_err() {
        return Err(input("The recording is too long to save."));
    }
    let slot = |pkt: &PacketInfo| tracks.iter().position(|track| track.id == pkt.track);
    let mut counts = vec![0usize; tracks.len()];
    for pkt in packets {
        if let Some(track_idx) = slot(pkt) {
            counts[track_idx] += 1;
        }
    }
    let mut lists: Vec<Vec<u32>> = counts
        .iter()
        .map(|&count| Vec::with_capacity(count))
        .collect();
    for (idx, pkt) in packets.iter().enumerate() {
        if let Some(track_idx) = slot(pkt) {
            lists[track_idx].push(saturate::<u32, _>(idx));
        }
    }
    let items: Vec<Vec<Item>> = lists
        .iter()
        .map(|list| {
            list.iter()
                .map(|&idx| {
                    let pkt = &packets[saturate::<usize, _>(idx)];
                    Item {
                        pts: pkt.pts,
                        duration: pkt.duration,
                        keyframe: pkt.keyframe,
                    }
                })
                .collect()
        })
        .collect();
    let video = (0..tracks.len()).find(|&idx| tracks[idx].is_video() && !items[idx].is_empty());
    let base = match video {
        Some(video_idx) => {
            let key = items[video_idx]
                .iter()
                .find(|item| item.keyframe)
                .ok_or_else(|| input("The video has no keyframe, so it can't be saved."))?;
            secs(key.pts, tracks[video_idx].timescale())
        }
        None => (0..tracks.len())
            .filter_map(|idx| {
                items[idx]
                    .first()
                    .map(|item| secs(item.pts, tracks[idx].timescale()))
            })
            .fold(f64::INFINITY, f64::min),
    };
    if !base.is_finite() {
        return Err(input("There's no video or audio to save."));
    }
    let start = base + options.start.unwrap_or(0.0).max(0.0);
    let end = options.end.map_or(f64::INFINITY, |end_sec| base + end_sec);
    let chosen = select(tracks, &items, start, end)?;
    drop(items);
    let picked: Vec<Vec<u32>> = chosen
        .into_iter()
        .zip(lists)
        .map(|(chosen, list)| chosen.into_iter().map(|idx| list[idx]).collect())
        .collect();

    let mut plans = Vec::new();
    for (track_idx, list) in picked.into_iter().enumerate() {
        if list.is_empty() {
            continue;
        }
        plans.push(TrackPlan {
            samples: track_samples(&tracks[track_idx], &list, packets)?,
            track: tracks[track_idx].clone(),
        });
    }
    if plans.is_empty() {
        return Err(input("There's no video or audio in that range."));
    }
    let zero = match plans.iter().find(|plan| plan.track.is_video()) {
        Some(video_plan) => (min_pts(&video_plan.samples), video_plan.track.timescale()),
        None => plans
            .iter()
            .map(|plan| (min_pts(&plan.samples), plan.track.timescale()))
            .min_by(|left, right| secs(left.0, left.1).total_cmp(&secs(right.0, right.1)))
            .unwrap_or((0, 1)),
    };
    Ok(Plan {
        tracks: plans,
        zero,
    })
}

impl Plan {
    pub(crate) fn order(&self) -> impl Iterator<Item = (usize, &Sample)> {
        let mut next = vec![0usize; self.tracks.len()];
        std::iter::from_fn(move || {
            let track_idx = (0..self.tracks.len())
                .filter_map(|idx| {
                    self.tracks[idx]
                        .samples
                        .get(next[idx])
                        .map(|sample| (idx, sample.packet))
                })
                .min_by_key(|&(_, packet)| packet)?
                .0;
            let sample = &self.tracks[track_idx].samples[next[track_idx]];
            next[track_idx] += 1;
            Some((track_idx, sample))
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    pub(crate) pts: i64,
    pub(crate) duration: u32,
    pub(crate) keyframe: bool,
}

pub(crate) fn select(
    tracks: &[Track],
    items: &[Vec<Item>],
    start: f64,
    end: f64,
) -> io::Result<Vec<Vec<usize>>> {
    if end <= start {
        return Err(input("The end of the clip is before its start."));
    }
    let video = (0..tracks.len()).find(|&idx| tracks[idx].is_video() && !items[idx].is_empty());
    let mut picked: Vec<Vec<usize>> = vec![Vec::new(); tracks.len()];
    let mut window_start = start;
    if let Some(video_idx) = video {
        let ts = tracks[video_idx].timescale();
        let list = &items[video_idx];
        let first_key = list
            .iter()
            .position(|item| item.keyframe)
            .ok_or_else(|| input("The video has no keyframe, so it can't be saved."))?;
        let key = (first_key..list.len())
            .rev()
            .find(|&key_idx| list[key_idx].keyframe && secs(list[key_idx].pts, ts) <= start + 1e-9)
            .unwrap_or(first_key);
        let last_key = (key..list.len())
            .rev()
            .find(|&key_idx| secs(list[key_idx].pts, ts) < end)
            .unwrap_or(key);
        picked[video_idx] = (key..=last_key).collect();
        window_start = secs(list[key].pts, ts);
    }
    for (track_idx, track) in tracks.iter().enumerate() {
        if Some(track_idx) == video {
            continue;
        }
        let ts = track.timescale();
        let list = &items[track_idx];
        let is_video = track.is_video();
        let mut chosen: Vec<usize> = (0..list.len())
            .filter(|&item_idx| {
                let item = &list[item_idx];
                let at = secs(item.pts, ts);
                let starts_in = if is_video {
                    at >= window_start - 1e-9
                } else {
                    secs(item.pts + i64::from(item.duration), ts) > window_start + 1e-9
                };
                starts_in && at < end
            })
            .collect();
        if is_video {
            let first_key = chosen
                .iter()
                .position(|&item_idx| list[item_idx].keyframe)
                .unwrap_or(chosen.len());
            chosen.drain(..first_key);
        } else if let Some(&first) = chosen.first()
            && first > 0
        {
            chosen.insert(0, first - 1);
        }
        picked[track_idx] = chosen;
    }
    Ok(picked)
}

pub(crate) fn min_pts(samples: &[Sample]) -> i64 {
    samples.iter().map(|sample| sample.pts).min().unwrap_or(0)
}
