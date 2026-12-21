use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bt_num::{int_to_f64, saturate};
use sha2::{Digest, Sha256};

use crate::Ffmpeg;
use crate::leftovers::DOWNLOAD_PREFIX;
use crate::locate::{exe_name, from_exe};
use crate::proc::CANCELED;

pub(crate) const BUILD_TAG: &str = "autobuild-2026-10-18-13-01";
pub(crate) const BUILD_ASSET: &str = "ffmpeg-n9.0.2-28-g669f5ab083-win64-gpl-9.0.zip";
pub(crate) const BUILD_SHA256: &str =
    "a38198cc130ed3fa02097d0baebcea9c1b8a9d9d3d1d8161d691d1f03709158b";
pub(crate) const BUILD_BYTES: u64 = 193_978_993;
const RELEASES: &str = "https://github.com/BtbN/FFmpeg-Builds/releases/download";
const CHECKSUMS: &str = "checksums.sha256";
const MISMATCH: &str = "The ffmpeg download didn't match its checksum, so it wasn't installed.";
const DOWNLOAD_SHARE: f64 = 0.95;
const DIDNT_START: &str = "The downloaded ffmpeg didn't start.";
const TOOLS: [&str; 2] = ["ffmpeg", "ffprobe"];

pub(crate) fn release_url(name: &str) -> String {
    format!("{RELEASES}/{BUILD_TAG}/{name}")
}

pub(crate) fn checksum_for(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let (hash, rest) = line.split_once(char::is_whitespace)?;
        let file = rest.trim().trim_start_matches('*');
        let valid = hash.len() == 64 && hash.chars().all(|ch| ch.is_ascii_hexdigit());
        (valid && file == name).then(|| hash.to_ascii_lowercase())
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
    format!("Couldn't download ffmpeg: {err}")
}

fn disk_error(err: impl std::fmt::Display) -> String {
    format!("Couldn't save ffmpeg: {err}")
}

pub(crate) fn download(
    app_ffmpeg_dir: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Ffmpeg, String> {
    std::fs::create_dir_all(app_ffmpeg_dir).map_err(disk_error)?;
    let temp = app_ffmpeg_dir.join(format!("{DOWNLOAD_PREFIX}{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(disk_error)?;
    let result = install(app_ffmpeg_dir, &temp, progress, cancel);
    let _ = std::fs::remove_dir_all(&temp);
    result
}

fn install(
    app_ffmpeg_dir: &Path,
    temp: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<Ffmpeg, String> {
    progress(0.0);
    let sums = agent(Duration::from_secs(60))
        .get(&release_url(CHECKSUMS))
        .call()
        .map_err(net_error)?
        .body_mut()
        .read_to_string()
        .map_err(net_error)?;
    let listed = checksum_for(&sums, BUILD_ASSET).ok_or(MISMATCH)?;
    if listed != BUILD_SHA256 {
        return Err(MISMATCH.into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(CANCELED.into());
    }
    let zip_path = temp.join(BUILD_ASSET);
    let digest = fetch(&zip_path, progress, cancel)?;
    if digest != BUILD_SHA256 {
        return Err(MISMATCH.into());
    }
    extract(&zip_path, temp, cancel)?;
    if from_exe(&temp.join(exe_name("ffmpeg"))).is_none() {
        return Err(DIDNT_START.into());
    }
    swap_in(temp, app_ffmpeg_dir, &temp.join("replaced"))?;
    progress(1.0);
    from_exe(&app_ffmpeg_dir.join(exe_name("ffmpeg"))).ok_or_else(|| DIDNT_START.to_string())
}

fn swap_in(fresh: &Path, app_ffmpeg_dir: &Path, aside: &Path) -> Result<(), String> {
    let names = TOOLS.map(exe_name);
    std::fs::create_dir_all(aside).map_err(disk_error)?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let steps = names
        .iter()
        .filter(|name| app_ffmpeg_dir.join(name).exists())
        .map(|name| (app_ffmpeg_dir.join(name), aside.join(name)))
        .chain(
            names
                .iter()
                .map(|name| (fresh.join(name), app_ffmpeg_dir.join(name))),
        );
    for (from, to) in steps {
        if let Err(err) = std::fs::rename(&from, &to) {
            for (back_from, back_to) in moved.iter().rev() {
                let _ = std::fs::rename(back_to, back_from);
            }
            return Err(disk_error(err));
        }
        moved.push((from, to));
    }
    Ok(())
}

fn fetch(zip_path: &Path, progress: &dyn Fn(f64), cancel: &AtomicBool) -> Result<String, String> {
    let mut resp = agent(Duration::from_mins(30))
        .get(&release_url(BUILD_ASSET))
        .call()
        .map_err(net_error)?;
    let total = resp.body().content_length().unwrap_or(BUILD_BYTES).max(1);
    let mut reader = resp.body_mut().as_reader();
    let mut file = BufWriter::new(File::create(zip_path).map_err(disk_error)?);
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
        progress((int_to_f64(received) / int_to_f64(total)).min(1.0) * DOWNLOAD_SHARE);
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

fn extract(zip_path: &Path, temp: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let bad_zip = |err: zip::result::ZipError| format!("The ffmpeg download is damaged: {err}");
    let file = File::open(zip_path).map_err(disk_error)?;
    let mut archive = zip::ZipArchive::new(BufReader::new(file)).map_err(bad_zip)?;
    let wanted = TOOLS.map(exe_name);
    let mut found = [false; TOOLS.len()];
    for idx in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(CANCELED.into());
        }
        let mut entry = archive.by_index(idx).map_err(bad_zip)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(bad_zip)?
            .replace('\\', "/")
            .to_ascii_lowercase();
        let Some(tool_idx) = wanted
            .iter()
            .position(|tool| name.ends_with(&format!("/bin/{}", tool.to_ascii_lowercase())))
        else {
            continue;
        };
        if found[tool_idx] {
            continue;
        }
        let mut out =
            BufWriter::new(File::create(temp.join(&wanted[tool_idx])).map_err(disk_error)?);
        std::io::copy(&mut entry, &mut out).map_err(disk_error)?;
        out.flush().map_err(disk_error)?;
        found[tool_idx] = true;
    }
    if found.contains(&false) {
        return Err("The ffmpeg download didn't contain ffmpeg.exe and ffprobe.exe.".into());
    }
    Ok(())
}
