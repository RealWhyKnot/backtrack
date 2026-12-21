use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::drivers::display_drivers;
use crate::media_cache::PART_SEQ;
use crate::proc::{QUIET, command, output};
use crate::{ExportEncoder, Ffmpeg, OutCodec};

const TEST_TIMEOUT: Duration = Duration::from_secs(20);
const CACHE_FILE: &str = "encoders.json";

struct Candidate {
    name: &'static str,
    codec: OutCodec,
    hardware: bool,
    label: &'static str,
}

const fn candidate(
    name: &'static str,
    codec: OutCodec,
    hardware: bool,
    label: &'static str,
) -> Candidate {
    Candidate {
        name,
        codec,
        hardware,
        label,
    }
}

static FAMILIES: [[Candidate; 3]; 4] = [
    [
        candidate(
            "h264_nvenc",
            OutCodec::H264,
            true,
            "NVIDIA H.264 (graphics card)",
        ),
        candidate(
            "hevc_nvenc",
            OutCodec::Hevc,
            true,
            "NVIDIA HEVC (graphics card)",
        ),
        candidate(
            "av1_nvenc",
            OutCodec::Av1,
            true,
            "NVIDIA AV1 (graphics card)",
        ),
    ],
    [
        candidate(
            "h264_amf",
            OutCodec::H264,
            true,
            "AMD H.264 (graphics card)",
        ),
        candidate("hevc_amf", OutCodec::Hevc, true, "AMD HEVC (graphics card)"),
        candidate("av1_amf", OutCodec::Av1, true, "AMD AV1 (graphics card)"),
    ],
    [
        candidate(
            "h264_qsv",
            OutCodec::H264,
            true,
            "Intel H.264 (graphics card)",
        ),
        candidate(
            "hevc_qsv",
            OutCodec::Hevc,
            true,
            "Intel HEVC (graphics card)",
        ),
        candidate("av1_qsv", OutCodec::Av1, true, "Intel AV1 (graphics card)"),
    ],
    [
        candidate("libx264", OutCodec::H264, false, "H.264 (processor)"),
        candidate("libx265", OutCodec::Hevc, false, "HEVC (processor)"),
        candidate("libsvtav1", OutCodec::Av1, false, "AV1 (processor)"),
    ],
];

#[derive(Serialize, Deserialize)]
struct Cache {
    ffmpeg: PathBuf,
    version: String,
    #[serde(default)]
    drivers: String,
    working: Vec<String>,
}

pub(crate) fn encoder(name: &str) -> Option<ExportEncoder> {
    FAMILIES
        .iter()
        .flatten()
        .find(|cand| cand.name == name)
        .map(|cand| ExportEncoder {
            name: cand.name.into(),
            codec: cand.codec,
            hardware: cand.hardware,
            label: cand.label.into(),
        })
}

fn ordered(working: &[String]) -> Vec<ExportEncoder> {
    FAMILIES
        .iter()
        .flatten()
        .filter(|cand| working.iter().any(|work_name| work_name == cand.name))
        .filter_map(|cand| encoder(cand.name))
        .collect()
}

fn test_one(ff: &Ffmpeg, name: &str) -> bool {
    output(
        command(&ff.exe).args(QUIET).args([
            "-f",
            "lavfi",
            "-i",
            "color=black:s=256x144:r=30",
            "-frames:v",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            name,
            "-f",
            "null",
            "-",
        ]),
        Some(TEST_TIMEOUT),
    )
    .is_ok()
}

fn test_family(ff: &Ffmpeg, family: &[Candidate]) -> Vec<String> {
    family
        .iter()
        .filter(|cand| test_one(ff, cand.name))
        .map(|cand| cand.name.to_owned())
        .collect()
}

pub(crate) fn test_all(ff: &Ffmpeg) -> Vec<String> {
    std::thread::scope(|scope| {
        let jobs = FAMILIES.each_ref().map(|family| {
            let job = std::thread::Builder::new()
                .name(format!("encoder-test-{}", family[0].name))
                .spawn_scoped(scope, move || test_family(ff, family));
            (family, job)
        });
        jobs.into_iter()
            .flat_map(|(family, job)| {
                job.ok()
                    .and_then(|thread| thread.join().ok())
                    .unwrap_or_else(|| test_family(ff, family))
            })
            .collect()
    })
}

pub(crate) fn export_encoders(ff: &Ffmpeg, cache_dir: &Path) -> Vec<ExportEncoder> {
    let path = cache_dir.join(CACHE_FILE);
    let drivers = display_drivers();
    let cached = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Cache>(&bytes).ok())
        .filter(|entry| {
            entry.version == ff.version && entry.ffmpeg == ff.exe && entry.drivers == drivers
        });
    if let Some(cache) = cached {
        return ordered(&cache.working);
    }
    retest(ff, cache_dir, drivers)
}

fn retest(ff: &Ffmpeg, cache_dir: &Path, drivers: String) -> Vec<ExportEncoder> {
    let path = cache_dir.join(CACHE_FILE);
    let working = test_all(ff);
    if working.is_empty() {
        let _ = std::fs::remove_file(&path);
    } else {
        let cache = Cache {
            ffmpeg: ff.exe.clone(),
            version: ff.version.clone(),
            drivers,
            working: working.clone(),
        };
        if let Ok(json) = serde_json::to_vec_pretty(&cache) {
            let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
            let part = path.with_extension(format!("{}.{}.part", std::process::id(), seq));
            if let Err(err) = std::fs::create_dir_all(cache_dir)
                .and_then(|()| std::fs::write(&part, json))
                .and_then(|()| std::fs::rename(&part, &path))
            {
                let _ = std::fs::remove_file(&part);
                tracing::debug!("couldn't cache encoder support: {err}");
            }
        }
    }
    ordered(&working)
}

pub(crate) fn recheck(ff: &Ffmpeg, cache_dir: &Path, name: &str) -> Option<Vec<ExportEncoder>> {
    if test_one(ff, name) {
        return None;
    }
    tracing::warn!("{name} stopped working, testing the export encoders again");
    Some(retest(ff, cache_dir, display_drivers()))
}
