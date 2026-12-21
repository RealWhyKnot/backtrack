use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use bt_core::media::{PacketInfo, PacketSource, Track};
use bt_num::{int_to_f64, saturate};

use super::Reader;
use crate::plan::{Item, select};

pub(crate) struct RangeSource {
    file: File,
    tracks: Vec<Track>,
    infos: Vec<PacketInfo>,
    places: Vec<u64>,
}

fn secs(value: i64, ts: u32) -> f64 {
    int_to_f64(value) / f64::from(ts)
}

pub(crate) fn range(reader: Reader, start: f64, end: f64) -> io::Result<RangeSource> {
    let Reader {
        file,
        tracks,
        samples,
        ..
    } = reader;
    let items: Vec<Vec<Item>> = samples
        .iter()
        .map(|list| {
            list.iter()
                .map(|sample| Item {
                    pts: sample.pts,
                    duration: sample.duration,
                    keyframe: sample.keyframe,
                })
                .collect()
        })
        .collect();
    let mut picked: Vec<(usize, usize)> = select(&tracks, &items, start, end)?
        .into_iter()
        .enumerate()
        .flat_map(|(track_idx, chosen)| {
            chosen
                .into_iter()
                .map(move |sample_idx| (track_idx, sample_idx))
        })
        .collect();
    if picked.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "There's nothing in that part of the file.",
        ));
    }
    picked.sort_by_key(|&(track_idx, sample_idx)| {
        (samples[track_idx][sample_idx].offset, track_idx, sample_idx)
    });
    let mut last_dts: Vec<Option<i64>> = vec![None; tracks.len()];
    let ordered = picked.iter().all(|&(track_idx, sample_idx)| {
        let dts = samples[track_idx][sample_idx].dts;
        let ok = last_dts[track_idx].is_none_or(|prev_dts| prev_dts <= dts);
        last_dts[track_idx] = Some(dts);
        ok
    });
    if !ordered {
        picked.sort_by(|left, right| {
            let ta = secs(samples[left.0][left.1].dts, tracks[left.0].timescale());
            let tb = secs(samples[right.0][right.1].dts, tracks[right.0].timescale());
            ta.total_cmp(&tb)
                .then(left.0.cmp(&right.0))
                .then(left.1.cmp(&right.1))
        });
    }
    let mut used = vec![false; tracks.len()];
    for pair in &picked {
        used[pair.0] = true;
    }
    let infos = picked
        .iter()
        .map(|&(track_idx, sample_idx)| {
            let sample = &samples[track_idx][sample_idx];
            PacketInfo {
                track: tracks[track_idx].id,
                pts: sample.pts,
                dts: sample.dts,
                duration: sample.duration,
                keyframe: sample.keyframe,
                size: sample.size,
            }
        })
        .collect();
    let places = picked
        .iter()
        .map(|&(track_idx, sample_idx)| samples[track_idx][sample_idx].offset)
        .collect();
    let tracks = tracks
        .into_iter()
        .zip(used)
        .filter(|(_, is_used)| *is_used)
        .map(|(track, _)| track)
        .collect();
    Ok(RangeSource {
        file,
        tracks,
        infos,
        places,
    })
}

impl PacketSource for RangeSource {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn packets(&self) -> &[PacketInfo] {
        &self.infos
    }

    fn read(&mut self, index: usize, out: &mut Vec<u8>) -> io::Result<()> {
        let (Some(info), Some(&place)) = (self.infos.get(index), self.places.get(index)) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "No such packet."));
        };
        out.clear();
        out.resize(saturate::<usize, _>(info.size), 0);
        self.file.seek(SeekFrom::Start(place))?;
        self.file.read_exact(out)
    }
}
