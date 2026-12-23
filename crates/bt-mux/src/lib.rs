mod boxes;
mod plan;
mod probe;
mod read;
mod write;

pub use probe::{AudioProbe, Mp4Probe, probe_mp4};

use std::path::Path;

use bt_core::media::{PacketSource, Track};
use bt_num::int_to_f64;

#[derive(Clone, Debug, Default)]
pub struct MuxOptions {
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MuxReport {
    pub bytes: u64,
    pub duration: f64,
    pub video_frames: u64,
}

pub fn write_mp4(
    source: &mut dyn PacketSource,
    out: &Path,
    options: &MuxOptions,
) -> std::io::Result<MuxReport> {
    write::write(source, out, options, &write::Tuning::default())
}

pub fn flush_to_disk(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()
}

pub struct Mp4File {
    reader: read::Reader,
}

impl Mp4File {
    pub fn open(path: &Path) -> std::io::Result<Mp4File> {
        Ok(Mp4File {
            reader: read::open(path)?,
        })
    }

    #[must_use]
    pub fn tracks(&self) -> &[Track] {
        &self.reader.tracks
    }

    #[must_use]
    pub fn duration(&self) -> f64 {
        self.reader.duration
    }

    pub fn keyframes(&self) -> Vec<f64> {
        let Some(video_idx) = self
            .reader
            .tracks
            .iter()
            .position(bt_core::media::Track::is_video)
        else {
            return Vec::new();
        };
        let ts = f64::from(self.reader.tracks[video_idx].timescale());
        let mut times: Vec<f64> = self.reader.samples[video_idx]
            .iter()
            .filter(|sample| sample.keyframe)
            .map(|sample| int_to_f64(sample.pts) / ts)
            .collect();
        times.sort_by(f64::total_cmp);
        times
    }

    pub fn range(self, start: f64, end: f64) -> std::io::Result<Box<dyn PacketSource>> {
        Ok(Box::new(read::range(self.reader, start, end)?))
    }
}
