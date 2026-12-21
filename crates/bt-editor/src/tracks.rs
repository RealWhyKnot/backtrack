use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::Ordering;
use std::time::Duration;

use bt_core::file_cache::{FileStamp, WorkCache};
use bt_num::saturate;

use crate::media::mp4_audio;
use crate::media_cache::{PART_SEQ, cache_key, prune_cache, source_stamp, touch};
use crate::proc::{QUIET, background_command, run, thread_cap};
use crate::{Ffmpeg, MediaInfo, PREVIEW_CACHE};

const TRACK_TIMEOUT: Duration = Duration::from_secs(300);
static TRACKS: LazyLock<WorkCache<PathBuf, PathBuf>> = LazyLock::new(|| WorkCache::new(0));

pub(crate) fn track_args(info: &MediaInfo, index: u32, part: &Path) -> Result<Vec<String>, String> {
    let stream = info
        .audio
        .get(saturate::<usize, _>(index))
        .ok_or_else(|| "That audio track isn't in the file.".to_string())?;
    let mut args: Vec<String> = QUIET.iter().map(|flag| (*flag).to_string()).collect();
    args.push("-y".into());
    args.extend(thread_cap());
    args.push("-i".into());
    args.push(info.path.to_string_lossy().into_owned());
    args.push("-map".into());
    args.push(format!("0:a:{index}"));
    args.extend(["-vn", "-sn", "-dn"].map(String::from));
    if mp4_audio(&stream.codec) {
        args.extend(["-c:a", "copy"].map(String::from));
    } else {
        args.extend(["-c:a", "aac", "-b:a", "160k"].map(String::from));
    }
    args.extend(["-movflags", "+faststart", "-f", "mp4"].map(String::from));
    args.push(part.to_string_lossy().into_owned());
    Ok(args)
}

pub(crate) fn prepare_audio_track(
    ff: &Ffmpeg,
    info: &MediaInfo,
    index: u32,
    cache_dir: &Path,
) -> Result<PathBuf, String> {
    let stamp = source_stamp(&info.path)?;
    let key = cache_key(&stamp, &format!("audio-v1:{index}"));
    let target = cache_dir.join(format!("{key}.mp4"));
    if target.is_file() {
        touch(&target);
        return Ok(target);
    }
    TRACKS.get_or_run(&target, || {
        extract_track(ff, info, index, cache_dir, target.clone(), &stamp)
    })
}

fn extract_track(
    ff: &Ffmpeg,
    info: &MediaInfo,
    index: u32,
    cache_dir: &Path,
    target: PathBuf,
    stamp: &FileStamp,
) -> Result<PathBuf, String> {
    stamp.verify()?;
    if target.is_file() {
        touch(&target);
        return Ok(target);
    }
    std::fs::create_dir_all(cache_dir)
        .map_err(|err| format!("Couldn't create the preview folder: {err}"))?;
    let part = target.with_extension(format!(
        "{}-{}.part",
        std::process::id(),
        PART_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let args = track_args(info, index, &part)?;
    let result = run(
        background_command(&ff.exe).args(args),
        None,
        Some(TRACK_TIMEOUT),
        |_| {},
    )
    .map_err(String::from)
    .and_then(|()| stamp.verify().map_err(String::from))
    .and_then(|()| match std::fs::rename(&part, &target) {
        Ok(()) => Ok(()),
        Err(_) if target.is_file() => {
            let _ = std::fs::remove_file(&part);
            Ok(())
        }
        Err(err) => Err(format!("Couldn't save the preview sound: {err}")),
    });
    match result {
        Ok(()) => {
            prune_cache(cache_dir, PREVIEW_CACHE, Some(&target), usize::MAX);
            Ok(target)
        }
        Err(err) => {
            let _ = std::fs::remove_file(&part);
            tracing::warn!("audio track {index} of {}: {err}", info.path.display());
            Err(err)
        }
    }
}
