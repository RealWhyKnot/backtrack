use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bt_num::{int_to_f64, saturate};
use sha2::{Digest, Sha256};

use super::pick::{Build, Model, Pick};

pub(crate) struct Part {
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

const RELEASE: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/b5454";
const MODELS_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

pub(crate) const CPU: Part = Part {
    url: "whisper-bin-x64.zip",
    sha256: "6ba69e3482d7826214f90a6a9c84ca07782aec1e1d0c6a7c30c994fd5d816ccb",
    bytes: 8_928_640,
};

pub(crate) const CUDA: Part = Part {
    url: "whisper-bin-win-cuda-11.8.0-x64.zip",
    sha256: "e81c86c542be6e3d7b7245392d4e1c52ab6e5c61dbe38721754bc0ab59d4d027",
    bytes: 284_761_231,
};

pub(crate) const BASE: Part = Part {
    url: "ggml-base-q5_1.bin",
    sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
    bytes: 59_707_625,
};

pub(crate) const SMALL: Part = Part {
    url: "ggml-small-q5_1.bin",
    sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
    bytes: 190_085_487,
};

pub(crate) const TURBO: Part = Part {
    url: "ggml-large-v3-turbo-q5_0.bin",
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    bytes: 574_041_195,
};

pub const CANCELED: &str = "Download canceled.";
pub(crate) const EXE: &str = "whisper-cli.exe";
const MARKER: &str = "build.json";
const TEMP_PREFIX: &str = ".download-";
const MISMATCH: &str = "The subtitle download didn't match its checksum, so it wasn't installed.";
const SKIPPED: [&str; 4] = [
    "llama.dll",
    "parakeet.dll",
    "cudart32_110.dll",
    "cuinj64_118.dll",
];

pub(crate) fn build_part(build: Build) -> &'static Part {
    match build {
        Build::Cpu => &CPU,
        Build::Cuda => &CUDA,
    }
}

pub(crate) fn model_part(model: Model) -> &'static Part {
    match model {
        Model::Base => &BASE,
        Model::Small => &SMALL,
        Model::Turbo => &TURBO,
    }
}

fn build_dir(dir: &Path, build: Build) -> PathBuf {
    dir.join(match build {
        Build::Cpu => "cpu",
        Build::Cuda => "cuda",
    })
}

fn model_path(dir: &Path, model: Model) -> PathBuf {
    dir.join("models").join(model_part(model).url)
}

fn url_of(part: &Part) -> String {
    if std::path::Path::new(&part.url)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        format!("{RELEASE}/{}", part.url)
    } else {
        format!("{MODELS_URL}/{}", part.url)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Whisper {
    pub exe: PathBuf,
    pub model: PathBuf,
    pub build: Build,
}

pub(crate) fn has_build(dir: &Path, build: Build) -> bool {
    let at = build_dir(dir, build);
    let marker = std::fs::read_to_string(at.join(MARKER)).unwrap_or_default();
    marker.trim() == build_part(build).sha256 && at.join(EXE).is_file()
}

pub(crate) fn has_model(dir: &Path, model: Model) -> bool {
    std::fs::metadata(model_path(dir, model))
        .is_ok_and(|meta| meta.len() == model_part(model).bytes)
}

pub(crate) fn locate(dir: &Path, pick: Pick) -> Option<Whisper> {
    (has_build(dir, pick.build) && has_model(dir, pick.model)).then(|| Whisper {
        exe: build_dir(dir, pick.build).join(EXE),
        model: model_path(dir, pick.model),
        build: pick.build,
    })
}

pub(crate) fn missing_bytes(dir: &Path, pick: Pick) -> u64 {
    let build = if has_build(dir, pick.build) {
        0
    } else {
        build_part(pick.build).bytes
    };
    let model = if has_model(dir, pick.model) {
        0
    } else {
        model_part(pick.model).bytes
    };
    build + model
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
    format!("Couldn't download subtitles: {err}")
}

fn disk_error(err: impl std::fmt::Display) -> String {
    format!("Couldn't save subtitles: {err}")
}

pub(crate) fn clean_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

pub(crate) fn download(
    dir: &Path,
    pick: Pick,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Whisper, String> {
    std::fs::create_dir_all(dir).map_err(disk_error)?;
    let temp = dir.join(format!("{TEMP_PREFIX}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(disk_error)?;
    let result = install(dir, &temp, pick, progress, cancel);
    let _ = std::fs::remove_dir_all(&temp);
    result
}

fn install(
    dir: &Path,
    temp: &Path,
    pick: Pick,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Whisper, String> {
    progress(0.0);
    let total = int_to_f64(missing_bytes(dir, pick).max(1));
    let mut done = 0u64;
    if !has_build(dir, pick.build) {
        let part = build_part(pick.build);
        let zip_path = temp.join("build.zip");
        let digest = fetch(
            part,
            &zip_path,
            &|got| progress(int_to_f64(got) / total * 0.97),
            cancel,
        )?;
        if digest != part.sha256 {
            return Err(MISMATCH.into());
        }
        done += part.bytes;
        let fresh = temp.join("build");
        unpack(&zip_path, &fresh, cancel)?;
        if !fresh.join(EXE).is_file() {
            return Err(format!("The subtitle download didn't contain {EXE}."));
        }
        std::fs::write(fresh.join(MARKER), part.sha256).map_err(disk_error)?;
        swap_dir(&fresh, &build_dir(dir, pick.build), &temp.join("old-build"))?;
    }
    if !has_model(dir, pick.model) {
        let part = model_part(pick.model);
        let path = temp.join("model.bin");
        let digest = fetch(
            part,
            &path,
            &|got| progress(int_to_f64(done + got) / total * 0.97),
            cancel,
        )?;
        if digest != part.sha256 {
            return Err(MISMATCH.into());
        }
        let target = model_path(dir, pick.model);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(disk_error)?;
        }
        std::fs::rename(&path, &target).map_err(disk_error)?;
    }
    progress(1.0);
    locate(dir, pick).ok_or_else(|| "The subtitle download didn't install cleanly.".to_string())
}

fn swap_dir(fresh: &Path, target: &Path, aside: &Path) -> Result<(), String> {
    let had_old = target.exists();
    if had_old {
        std::fs::rename(target, aside).map_err(disk_error)?;
    }
    if let Err(err) = std::fs::rename(fresh, target) {
        if had_old {
            let _ = std::fs::rename(aside, target);
        }
        return Err(disk_error(err));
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
    let mut resp = agent(Duration::from_hours(1))
        .get(&url_of(part))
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
    Ok(crate::download::hex(&hasher.finalize()))
}

pub(crate) fn wanted(name: &str) -> Option<&str> {
    let file = name.rsplit('/').next()?;
    let lower = file.to_ascii_lowercase();
    let keep = lower == EXE
        || (std::path::Path::new(&lower)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
            && !SKIPPED.contains(&lower.as_str()));
    keep.then_some(file)
}

fn unpack(zip_path: &Path, into: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let bad_zip = |err: zip::result::ZipError| format!("The subtitle download is damaged: {err}");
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
        let Some(file_name) = wanted(&name) else {
            continue;
        };
        let mut out = BufWriter::new(File::create(into.join(file_name)).map_err(disk_error)?);
        std::io::copy(&mut entry, &mut out).map_err(disk_error)?;
        out.flush().map_err(disk_error)?;
    }
    Ok(())
}
