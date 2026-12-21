use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use bt_core::file_cache::{FileStamp, WorkCache};
use bt_num::saturate;

use crate::media_cache::{PART_SEQ, cache_key, prune_cache, source_stamp, touch};
use crate::{CacheLimits, PREVIEW_CACHE};

const PEAKS_CACHE: CacheLimits = CacheLimits {
    max_bytes: 32 << 20,
    ..PREVIEW_CACHE
};
const KEEP_WAVEFORMS: usize = 64;
const MAX_DISK_FILES: usize = 512;

pub struct PeaksCache {
    directory: PathBuf,
    memory: WorkCache<(FileStamp, u32, usize), Vec<f32>>,
    writing: Mutex<()>,
}

impl PeaksCache {
    pub const MAX_BUCKETS: usize = 20_000;

    #[must_use]
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            memory: WorkCache::new(KEEP_WAVEFORMS),
            writing: Mutex::new(()),
        }
    }

    pub fn prune(&self) {
        let _writing = self
            .writing
            .lock()
            .expect("writing lock is never held across a panic");
        prune_cache(&self.directory, PEAKS_CACHE, None, MAX_DISK_FILES);
    }

    pub fn get_or_decode(
        &self,
        path: &Path,
        track: u32,
        buckets: usize,
        decode: impl FnOnce() -> Result<Vec<f32>, String>,
    ) -> Result<Vec<f32>, String> {
        if buckets == 0 {
            return Ok(Vec::new());
        }
        if buckets > Self::MAX_BUCKETS {
            return Err("That waveform has too many points.".into());
        }
        let stamp = source_stamp(path)?;
        let key = (stamp, track, buckets);
        self.memory.get_or_run(&key, || {
            let stamp = &key.0;
            let name = cache_key(stamp, &format!("peaks-v2:{track}:{buckets}"));
            let target = self.directory.join(format!("{name}.peaks"));
            if let Some(peaks) = read(&target, buckets) {
                stamp.verify()?;
                touch(&target);
                return Ok(peaks);
            }
            let peaks = decode()?;
            if peaks.len() != buckets {
                return Err("Backtrack couldn't read the waveform.".into());
            }
            let _writing = self
                .writing
                .lock()
                .expect("writing lock is never held across a panic");
            stamp.verify()?;
            if let Err(err) = write(&target, &peaks, stamp) {
                tracing::debug!("couldn't cache the waveform: {err}");
            } else {
                prune_cache(&self.directory, PEAKS_CACHE, Some(&target), MAX_DISK_FILES);
            }
            stamp.verify()?;
            Ok(peaks)
        })
    }
}

fn read(path: &Path, buckets: usize) -> Option<Vec<f32>> {
    let size = buckets.checked_mul(size_of::<f32>())?;
    let mut data = Vec::new();
    File::open(path)
        .ok()?
        .take(saturate::<u64, _>(size).saturating_add(1))
        .read_to_end(&mut data)
        .ok()?;
    if data.len() != size {
        return None;
    }
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| {
            let peak = f32::from_le_bytes(*bytes);
            (0.0..=1.0).contains(&peak).then_some(peak)
        })
        .collect()
}

fn write(target: &Path, peaks: &[f32], stamp: &FileStamp) -> io::Result<()> {
    if let Some(directory) = target.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let part = target.with_extension(format!(
        "{}-{}.part",
        std::process::id(),
        PART_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let data: Vec<u8> = peaks.iter().flat_map(|peak| peak.to_le_bytes()).collect();
    let result = std::fs::write(&part, data)
        .and_then(|()| stamp.verify().map_err(io::Error::other))
        .and_then(|()| std::fs::rename(&part, target));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}
