use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bt_num::{int_to_f64, saturate};
use sha2::{Digest, Sha256};

use crate::blas_patch::{PATCHED_SHA256, Patch, Refused, SMALL_BUFFERS};

pub(crate) struct Part {
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub(crate) const LIB: Part = Part {
    url: "https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-win64-0.3.45.zip",
    sha256: "f1dcc9cca460630f81ea8f71794f69c80bed6556d2a4e6237b5785e1d2dff34b",
    bytes: 14_882_445,
};

pub(crate) const MODEL: Part = Part {
    url: "https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip",
    sha256: "30f26242c4eb449f948e42cb302dd7a686cb29a3423a8367f99ff41780942498",
    bytes: 41_205_931,
};

pub const DOWNLOAD_BYTES: u64 = LIB.bytes + MODEL.bytes;
pub(crate) const LIBRARIES: [&str; 4] = [
    "libvosk.dll",
    "libstdc++-6.dll",
    "libgcc_s_seh-1.dll",
    "libwinpthread-1.dll",
];
pub const CANCELED: &str = "Download canceled.";
const MARKER: &str = "pack.json";
const PARTS: [&str; 2] = ["lib", "model"];
pub(crate) const TEMP_PREFIX: &str = ".download-";
const MISMATCH: &str = "The speech download didn't match its checksum, so it wasn't installed.";
const MODEL_FILES: [&str; 3] = [
    "am/final.mdl",
    "conf/model.conf",
    "graph/phones/word_boundary.int",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub lib: PathBuf,
    pub model: PathBuf,
}

fn marker_text() -> String {
    serde_json::json!({ "lib": LIB.sha256, "model": MODEL.sha256, "libvosk.dll": PATCHED_SHA256 })
        .to_string()
}

fn stock_marker_text() -> String {
    serde_json::json!({ "lib": LIB.sha256, "model": MODEL.sha256 }).to_string()
}

fn marked(dir: &Path, text: &str) -> Option<Pack> {
    let marker = std::fs::read_to_string(dir.join(MARKER)).ok()?;
    if marker.trim() != text {
        return None;
    }
    let pack = Pack {
        lib: dir.join("lib"),
        model: dir.join("model"),
    };
    let complete = LIBRARIES.iter().all(|name| pack.lib.join(name).is_file())
        && MODEL_FILES
            .iter()
            .all(|name| pack.model.join(name).is_file());
    complete.then_some(pack)
}

#[must_use]
pub fn locate(dir: &Path) -> Option<Pack> {
    marked(dir, &marker_text())
}

pub fn upgrade(dir: &Path) {
    upgrade_with(dir, &SMALL_BUFFERS);
}

fn upgrade_with(dir: &Path, patch: &Patch<'_>) {
    let Some(pack) = marked(dir, &stock_marker_text()) else {
        return;
    };
    let done = patch_lib(&pack.lib, patch)
        .and_then(|_| std::fs::write(dir.join(MARKER), marker_text()).map_err(disk_error));
    match done {
        Ok(()) => tracing::info!("shrank the speech math buffers in {}", pack.lib.display()),
        Err(err) => tracing::warn!("left the speech pack as it was: {err}"),
    }
}

fn patch_lib(lib: &Path, patch: &Patch<'_>) -> Result<bool, String> {
    patch
        .file(&lib.join("libvosk.dll"))
        .map_err(|err| match err {
            Refused::Mismatch => MISMATCH.to_string(),
            Refused::Disk(disk_err) => disk_error(disk_err),
        })
}

fn agent(body_timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(body_timeout))
        .user_agent(format!("Backtrack/{}", env!("CARGO_PKG_VERSION")))
        .build();
    ureq::Agent::new_with_config(config)
}

fn net_error(err: impl std::fmt::Display) -> String {
    format!("Couldn't download speech recognition: {err}")
}

fn disk_error(err: impl std::fmt::Display) -> String {
    format!("Couldn't save speech recognition: {err}")
}

pub fn clean_leftovers(dir: &Path) {
    for folder in [dir.to_path_buf(), dir.join("lib")] {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(TEMP_PREFIX) {
                continue;
            }
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = std::fs::remove_dir_all(entry.path());
            } else {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

pub fn download(dir: &Path, progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<Pack, String> {
    std::fs::create_dir_all(dir).map_err(disk_error)?;
    let temp = dir.join(format!("{TEMP_PREFIX}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(disk_error)?;
    let result = install(dir, &temp, progress, cancel);
    let _ = std::fs::remove_dir_all(&temp);
    result
}

fn install(
    dir: &Path,
    temp: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Pack, String> {
    progress(0.0);
    let total = int_to_f64(DOWNLOAD_BYTES);
    let lib_zip = temp.join("lib.zip");
    let digest = fetch(
        &LIB,
        &lib_zip,
        &|got| progress(int_to_f64(got) / total * 0.98),
        cancel,
    )?;
    if digest != LIB.sha256 {
        return Err(MISMATCH.into());
    }
    let model_zip = temp.join("model.zip");
    let digest = fetch(
        &MODEL,
        &model_zip,
        &|got| progress(int_to_f64(LIB.bytes + got) / total * 0.98),
        cancel,
    )?;
    if digest != MODEL.sha256 {
        return Err(MISMATCH.into());
    }
    let lib = temp.join("lib");
    let model = temp.join("model");
    unpack(&lib_zip, &lib, cancel, &|path| {
        let name = path.rsplit('/').next()?;
        LIBRARIES
            .iter()
            .find(|want| want.eq_ignore_ascii_case(name))
            .map(PathBuf::from)
    })?;
    unpack(&model_zip, &model, cancel, &|path| {
        let (_, inside) = path.split_once('/')?;
        (!inside.is_empty()).then(|| PathBuf::from(inside))
    })?;
    for name in LIBRARIES {
        if !lib.join(name).is_file() {
            return Err(format!("The speech download didn't contain {name}."));
        }
    }
    for name in MODEL_FILES {
        if !model.join(name).is_file() {
            return Err("The speech model download is incomplete.".into());
        }
    }
    patch_lib(&lib, &SMALL_BUFFERS)?;
    swap_in(dir, temp)?;
    std::fs::write(dir.join(MARKER), marker_text()).map_err(disk_error)?;
    progress(1.0);
    locate(dir).ok_or_else(|| "The speech download didn't install cleanly.".to_string())
}

fn move_back(from: &Path, to: &Path, parts: &[&str]) {
    for part in parts.iter().rev() {
        let _ = std::fs::rename(from.join(part), to.join(part));
    }
}

fn swap_in(dir: &Path, temp: &Path) -> Result<(), String> {
    let old = temp.join("old");
    std::fs::create_dir_all(&old).map_err(disk_error)?;
    let mut aside = Vec::new();
    for part in PARTS {
        let target = dir.join(part);
        if !target.exists() {
            continue;
        }
        if let Err(err) = std::fs::rename(&target, old.join(part)) {
            move_back(&old, dir, &aside);
            return Err(disk_error(err));
        }
        aside.push(part);
    }
    for (placed, part) in PARTS.iter().enumerate() {
        if let Err(err) = std::fs::rename(temp.join(part), dir.join(part)) {
            move_back(dir, temp, &PARTS[..placed]);
            move_back(&old, dir, &aside);
            return Err(disk_error(err));
        }
    }
    Ok(())
}

fn fetch(
    part: &Part,
    path: &Path,
    progress: &dyn Fn(u64),
    cancel: &AtomicBool,
) -> Result<String, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELED.into());
    }
    let mut resp = agent(Duration::from_mins(30))
        .get(part.url)
        .call()
        .map_err(net_error)?;
    let mut reader = resp.body_mut().as_reader();
    let mut file = BufWriter::new(File::create(path).map_err(disk_error)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut received = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        let read_bytes = reader.read(&mut buf).map_err(net_error)?;
        if read_bytes == 0 {
            break;
        }
        hasher.update(&buf[..read_bytes]);
        file.write_all(&buf[..read_bytes]).map_err(disk_error)?;
        received += saturate::<u64, _>(read_bytes);
        progress(received.min(part.bytes));
    }
    file.flush().map_err(disk_error)?;
    Ok(hex(&hasher.finalize()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

fn unpack(
    zip_path: &Path,
    into: &Path,
    cancel: &AtomicBool,
    place: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<(), String> {
    let bad_zip = |err: zip::result::ZipError| format!("The speech download is damaged: {err}");
    let file = File::open(zip_path).map_err(disk_error)?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file)).map_err(bad_zip)?;
    std::fs::create_dir_all(into).map_err(disk_error)?;
    for idx in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        let mut entry = archive.by_index(idx).map_err(bad_zip)?;
        if entry.is_dir() {
            continue;
        }
        let Some(safe) = entry.enclosed_name() else {
            continue;
        };
        let name = safe.to_string_lossy().replace('\\', "/");
        let Some(relative) = place(&name) else {
            continue;
        };
        let target = into.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(disk_error)?;
        }
        let mut out = BufWriter::new(File::create(&target).map_err(disk_error)?);
        std::io::copy(&mut entry, &mut out).map_err(disk_error)?;
        out.flush().map_err(disk_error)?;
    }
    Ok(())
}
