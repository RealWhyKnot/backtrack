use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bt_core::media::{PacketSource, StreamKind, VideoCodec};
use bt_library::{ClipSource, MediaFacts, NewClip};
use bt_mux::MuxReport;
use crossbeam_channel::Sender;

use crate::backend::{Clips, Saver};
use crate::problems::{self, FolderTrouble};

pub(crate) const DESKTOP: &str = "Desktop";

const LIBRARY_RETRIES: [Duration; 2] = [Duration::from_millis(200), Duration::from_millis(800)];

pub(crate) struct SaveJob {
    pub source: Box<dyn PacketSource>,
    pub game: Option<String>,
    pub clips_dir: PathBuf,
    pub created: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SaveOutcome {
    Saved {
        path: PathBuf,
        game: Option<String>,
        seconds: f64,
        library_error: Option<String>,
    },
    Failed {
        error: String,
    },
    FolderFailed {
        error: String,
    },
}

pub(crate) fn spawn(
    job: SaveJob,
    saver: Arc<dyn Saver>,
    clips: Arc<dyn Clips>,
    done: Sender<SaveOutcome>,
) {
    let fallback = done.clone();
    let spawned = std::thread::Builder::new()
        .name("bt-save".into())
        .spawn(move || {
            #[cfg(windows)]
            bt_core::win::thread_background();
            let started = std::time::Instant::now();
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                run(job, saver.as_ref(), clips.as_ref())
            }))
            .unwrap_or_else(|payload| {
                tracing::error!("the save panicked: {}", panic_text(payload.as_ref()));
                SaveOutcome::Failed {
                    error: problems::SAVE_BROKE.into(),
                }
            });
            tracing::info!("save took {} ms", started.elapsed().as_millis());
            let kept = match &outcome {
                SaveOutcome::Saved { path, .. } => Some(path.clone()),
                _ => None,
            };
            let _ = done.send(outcome);
            if let Some(path) = kept
                && let Err(err) = bt_mux::flush_to_disk(&path)
            {
                tracing::warn!("couldn't flush {} to disk: {err}", path.display());
            }
        });
    if let Err(err) = spawned {
        let _ = fallback.send(SaveOutcome::Failed {
            error: problems::save_start_failed(&err.to_string()),
        });
    }
}

pub(crate) fn run(mut job: SaveJob, saver: &dyn Saver, clips: &dyn Clips) -> SaveOutcome {
    let title = job.game.clone().unwrap_or_else(|| DESKTOP.to_string());
    let path = clips.path_for(&job.clips_dir, job.game.as_deref(), job.created);
    if let Some(dir) = path.parent()
        && let Err(err) = std::fs::create_dir_all(dir)
    {
        tracing::warn!("couldn't create {}: {err}", dir.display());
        return SaveOutcome::FolderFailed {
            error: problems::folder_failed(&folder_trouble(dir, &err)),
        };
    }
    let report = match saver.write(job.source.as_mut(), &path, &title) {
        Ok(report) => report,
        Err(err) => {
            return SaveOutcome::Failed {
                error: problems::write_failed(&path, &err.to_string()),
            };
        }
    };
    let clip = NewClip {
        path: path.clone(),
        game: title.clone(),
        title,
        created: job.created,
        facts: facts(job.source.as_ref(), &report),
        source: ClipSource::Backtrack,
        parent_id: None,
    };
    let library_error = add_to_library(clips, &clip, &path);
    SaveOutcome::Saved {
        path,
        game: job.game,
        seconds: report.duration,
        library_error,
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown panic")
}

fn add_to_library(clips: &dyn Clips, clip: &NewClip, path: &Path) -> Option<String> {
    let mut waits = LIBRARY_RETRIES.iter();
    loop {
        match clips.add(clip.clone()) {
            Ok(_) => return None,
            Err(err) => {
                if let Some(&wait) = waits.next() {
                    tracing::warn!(
                        "couldn't add {} to the library, trying again: {err}",
                        path.display()
                    );
                    std::thread::sleep(wait);
                } else {
                    tracing::warn!(
                        "saved {} but couldn't add it to the library: {err}",
                        path.display()
                    );
                    return Some(err);
                }
            }
        }
    }
}

fn folder_trouble<'path>(dir: &'path Path, error: &std::io::Error) -> FolderTrouble<'path> {
    match dir.ancestors().find(|ancestor| ancestor.is_file()) {
        Some(file) => FolderTrouble::IsFile(file),
        None if error.kind() == std::io::ErrorKind::PermissionDenied => {
            FolderTrouble::NotAllowed(dir)
        }
        None => FolderTrouble::Other(dir),
    }
}

pub(crate) fn facts(source: &dyn PacketSource, report: &MuxReport) -> MediaFacts {
    let mut facts = MediaFacts {
        duration: report.duration,
        ..MediaFacts::default()
    };
    for track in source.tracks() {
        match &track.kind {
            StreamKind::Video(video) => {
                facts.width = video.width;
                facts.height = video.height;
                facts.fps = f64::from(video.fps_num) / f64::from(video.fps_den.max(1));
                facts.codec = codec_name(video.codec).to_string();
            }
            StreamKind::Audio(_) => facts.audio_tracks += 1,
        }
    }
    facts
}

fn codec_name(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "h264",
        VideoCodec::Hevc => "hevc",
        VideoCodec::Av1 => "av1",
    }
}
