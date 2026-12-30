use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::Json;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use bt_core::file_cache::FileStamp;
use bt_editor::{
    ExportEncoder, Failure, MediaInfo, OutFormat, Overlay, PeaksCache, Playback, Project,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiError, Reply, Shared, blocking, empty, ffmpeg_status, off_thread};
use crate::backend::ExportRun;
use crate::state::{AppState, INTERNAL_ERROR, JobKind, JobState, JobView, Throttle};
use crate::util::decode_base64;
use crate::win::is_video_path;

fn check_video_path(path: &FsPath) -> Result<(), ApiError> {
    if !path.is_absolute() || !is_video_path(path) {
        return Err(ApiError::bad("That isn't a video file Backtrack can open."));
    }
    Ok(())
}

fn check_video_file(path: &FsPath) -> Result<(), ApiError> {
    if !path.is_file() {
        return Err(ApiError::gone("That file isn't there anymore."));
    }
    Ok(())
}

pub(super) async fn check_video(path: &FsPath) -> Result<(), ApiError> {
    check_video_path(path)?;
    let path = path.to_path_buf();
    off_thread(move || check_video_file(&path)).await
}

fn file_stamp(path: &FsPath) -> Result<FileStamp, ApiError> {
    FileStamp::read(path).map_err(|err| {
        tracing::debug!(path = %path.display(), "media source metadata: {err}");
        ApiError::gone("That file isn't there anymore.")
    })
}

#[derive(Deserialize)]
pub(super) struct Open {
    path: PathBuf,
}

pub(super) async fn open(state: Shared, Json(body): Json<Open>) -> Reply {
    let path = body.path;
    check_video_path(&path)?;
    let shared = Arc::clone(&state.0);
    let probe_path = path.clone();
    let (probed, playback, project, clip, stamp) = off_thread(move || {
        let stamp = file_stamp(&probe_path)?;
        let probed = shared.probe(&stamp);
        let playback = probed.as_ref().map_or(Playback::Direct, |info| {
            shared.backends.editor.playback(info)
        });
        let library = &shared.backends.library;
        let project = library
            .load_project(&probe_path)
            .ok()
            .flatten()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let clip = library.find_by_path(&probe_path).ok().flatten();
        Ok((probed, playback, project, clip, stamp))
    })
    .await?;
    let (info, probe_error) = match probed {
        Ok(info) => (Some(info), None),
        Err(err) => (None, Some(err)),
    };
    let mut reply = json!({
        "path": path,
        "info": info,
        "probe_error": probe_error,
        "playback": playback,
        "project": project,
        "clip": clip,
        "url": Value::Null,
        "job": Value::Null,
    });
    match (playback, info) {
        (Playback::Direct, _) | (_, None) => reply["url"] = json!(AppState::media_url(&path)),
        (_, Some(info)) => reply["job"] = json!(start_preview(&state.0, info, stamp)),
    }
    Ok(Json(reply))
}

fn start_preview(state: &Arc<AppState>, info: MediaInfo, stamp: FileStamp) -> u64 {
    let (id, cancel) = match state.preview_job(&stamp) {
        (id, None) => return id,
        (id, Some(cancel)) => (id, cancel),
    };
    let guard = state.guard_job(id);
    let state = Arc::clone(state);
    tokio::task::spawn_blocking(move || {
        let throttle = Throttle::new();
        let progress = |frac: f64| {
            if throttle.ready(frac) {
                state.job_progress(id, frac);
            }
        };
        let outcome = if cancel.load(Ordering::SeqCst) {
            Err(String::from("Preview cancelled."))
        } else {
            stamp.verify().map_err(String::from).and_then(|()| {
                state
                    .backends
                    .editor
                    .prepare_preview(&info, &progress, &cancel)
            })
        };
        if let Err(error) = &outcome
            && !cancel.load(Ordering::SeqCst)
        {
            tracing::warn!(job = id, path = %info.path.display(), %error, "couldn't prepare the preview");
        }
        guard.finish(outcome.map(|path| AppState::media_url(&path)));
    });
    id
}

#[derive(Deserialize)]
pub(super) struct PeaksParams {
    path: PathBuf,
    #[serde(default)]
    track: u32,
    #[serde(default)]
    buckets: usize,
}

pub(super) async fn peaks(state: Shared, Query(params): Query<PeaksParams>) -> Reply {
    check_video(&params.path).await?;
    let buckets = if params.buckets == 0 {
        2000
    } else {
        params.buckets.clamp(50, PeaksCache::MAX_BUCKETS)
    };
    let permit = Arc::clone(&state.waveforms)
        .acquire_owned()
        .await
        .map_err(|err| {
            tracing::debug!("waveform permit: {err}");
            ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, INTERNAL_ERROR)
        })?;
    let editor = Arc::clone(&state.backends.editor);
    let peaks = blocking(move || {
        let _permit = permit;
        editor.peaks(&params.path, params.track, buckets)
    })
    .await?;
    let rounded: Vec<f32> = peaks
        .iter()
        .map(|val| (val.clamp(0.0, 1.0) * 1000.0).round() / 1000.0)
        .collect();
    Ok(Json(json!({ "peaks": rounded })))
}

#[derive(Deserialize)]
pub(super) struct SaveProject {
    path: PathBuf,
    project: Value,
}

pub(super) async fn save_project(state: Shared, Json(body): Json<SaveProject>) -> Reply {
    if !body.path.is_absolute() {
        return Err(ApiError::bad("That isn't a video file Backtrack can open."));
    }
    serde_json::from_value::<Project>(body.project.clone())
        .map_err(|err| ApiError::bad(format!("The edit couldn't be read: {err}")))?;
    let library = Arc::clone(&state.backends.library);
    let text = body.project.to_string();
    blocking(move || library.save_project(&body.path, &text)).await?;
    Ok(empty())
}

async fn read_project(value: Value) -> Result<Project, ApiError> {
    let project: Project = serde_json::from_value(value)
        .map_err(|err| ApiError::bad(format!("The edit couldn't be read: {err}")))?;
    check_video(&project.source).await?;
    if project.trim.end <= project.trim.start {
        return Err(ApiError::bad(
            "The clip is empty. Move the end marker after the start.",
        ));
    }
    Ok(project)
}

pub(super) async fn media_info(
    state: &Arc<AppState>,
    path: &FsPath,
) -> Result<MediaInfo, ApiError> {
    check_video_path(path)?;
    let state = Arc::clone(state);
    let probe_path = path.to_path_buf();
    off_thread(move || {
        state
            .probe(&file_stamp(&probe_path)?)
            .map_err(ApiError::bad)
    })
    .await
}

fn output_path(state: &AppState, project: &Project) -> PathBuf {
    project
        .output
        .path
        .clone()
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            state
                .backends
                .editor
                .default_output_path(&project.source, project.output.format)
        })
}

#[derive(Deserialize)]
pub(super) struct ProjectBody {
    project: Value,
    #[serde(default)]
    overwrite: bool,
}

async fn check_output(
    source: &FsPath,
    output: &FsPath,
    format: OutFormat,
    overwrite: bool,
) -> Result<(), ApiError> {
    let (source, output) = (source.to_path_buf(), output.to_path_buf());
    off_thread(move || {
        bt_editor::check_output(&source, &output, format).map_err(ApiError::bad)?;
        if !overwrite && output.exists() {
            return Err(
                ApiError::new(StatusCode::CONFLICT, "That file already exists.")
                    .with(json!({ "exists": true })),
            );
        }
        Ok(())
    })
    .await
}

pub(super) async fn export_options(state: Shared, Json(body): Json<ProjectBody>) -> Reply {
    let project = read_project(body.project).await?;
    let ffmpeg = ffmpeg_status(&state.0).await?;
    let info = media_info(&state.0, &project.source).await.ok();
    let editor = Arc::clone(&state.backends.editor);
    let check = project.clone();
    let (fast_trim, encoders) = blocking(move || {
        let fast = info
            .as_ref()
            .is_some_and(|media| editor.can_fast_trim(&check, media));
        Ok((fast, editor.encoders()))
    })
    .await?;
    Ok(Json(json!({
        "fast_trim": fast_trim,
        "default_output": state.backends.editor.default_output_path(&project.source, project.output.format),
        "output": output_path(&state.0, &project),
        "encoders": encoders,
        "ffmpeg": ffmpeg,
    })))
}

#[derive(Deserialize)]
pub(super) struct OverlayUpload {
    layer_id: String,
    png: String,
}

#[derive(Deserialize)]
pub(super) struct ExportBody {
    project: Value,
    #[serde(default)]
    overlays: Vec<OverlayUpload>,
    #[serde(default)]
    overwrite: bool,
}

fn safe_name(id: &str) -> String {
    let clean: String = id
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_')
        .take(40)
        .collect();
    if clean.is_empty() {
        "layer".into()
    } else {
        clean
    }
}

fn export_busy(running: u64) -> ApiError {
    ApiError::bad("Another export is still running. Wait for it or cancel it.")
        .with(json!({ "job": running }))
}

fn decode_overlays(overlays: Vec<OverlayUpload>) -> Result<Vec<(String, Vec<u8>)>, ApiError> {
    let mut pngs = Vec::with_capacity(overlays.len());
    for overlay in overlays {
        let bytes = decode_base64(&overlay.png).map_err(ApiError::bad)?;
        if !bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
            return Err(ApiError::bad(
                "A text layer image didn't arrive as a PNG. Try exporting again.",
            ));
        }
        pngs.push((overlay.layer_id, bytes));
    }
    Ok(pngs)
}

fn write_overlays(work_dir: &FsPath, pngs: Vec<(String, Vec<u8>)>) -> Result<Vec<Overlay>, String> {
    std::fs::create_dir_all(work_dir).map_err(|err| {
        String::from(Failure::from_io(
            &err,
            work_dir,
            "Couldn't prepare the export folder",
        ))
    })?;
    let mut overlays = Vec::with_capacity(pngs.len());
    for (idx, (layer_id, bytes)) in pngs.into_iter().enumerate() {
        let png = work_dir.join(format!("{idx:02}-{}.png", safe_name(&layer_id)));
        std::fs::write(&png, bytes).map_err(|err| {
            String::from(Failure::from_io(&err, &png, "Couldn't save a text layer"))
        })?;
        overlays.push(Overlay { layer_id, png });
    }
    Ok(overlays)
}

struct ExportStart {
    id: u64,
    project: Project,
    info: MediaInfo,
    pngs: Vec<(String, Vec<u8>)>,
    work_dir: PathBuf,
}

fn start_export(state: &Arc<AppState>, start: ExportStart) -> Result<Arc<dyn ExportRun>, String> {
    let ExportStart {
        id,
        project,
        info,
        pngs,
        work_dir,
    } = start;
    let started = write_overlays(&work_dir, pngs).and_then(|overlays| {
        let throttle = Throttle::new();
        let progress_state = Arc::clone(state);
        let on_progress = Box::new(move |frac: f64| {
            if throttle.ready(frac) {
                progress_state.job_progress(id, frac);
            }
        });
        state
            .backends
            .editor
            .export(&project, &info, &overlays, &work_dir, on_progress)
    });
    match started {
        Ok(run) => {
            state.attach_export(id, Arc::clone(&run));
            Ok(run)
        }
        Err(err) => {
            let _ = std::fs::remove_dir_all(&work_dir);
            Err(err)
        }
    }
}

fn plain_error(what: &str, failure: &Failure) -> String {
    if !failure.is_canceled() {
        tracing::warn!("{what} failed: {failure:?}");
    }
    failure.to_string()
}

fn can_retry_on_cpu(state: &AppState, encoder: &ExportEncoder, failure: &Failure) -> bool {
    encoder.hardware
        && failure.blames_encoder(&encoder.name)
        && state
            .backends
            .editor
            .encoders()
            .iter()
            .any(|enc| !enc.hardware && enc.codec == encoder.codec)
}

fn explain_failure(state: &AppState, id: u64, run: &dyn ExportRun, failure: &Failure) {
    let Some(details) = failure.details() else {
        return;
    };
    let encoder = run.encoder();
    let used = encoder.map_or_else(String::new, |enc| {
        format!("Encoder: {} ({})\n", enc.label, enc.name)
    });
    let details = format!("{details}\n\n{used}Backtrack {}", bt_core::version::VERSION);
    let cpu_retry = encoder.is_some_and(|enc| can_retry_on_cpu(state, enc, failure));
    state.explain_failure(id, cpu_retry, details);
}

fn finish_export(state: Arc<AppState>, id: u64, run: Arc<dyn ExportRun>, work_dir: PathBuf) {
    let guard = state.guard_job(id);
    tokio::task::spawn_blocking(move || {
        let outcome = run
            .wait()
            .map(|out_path| out_path.display().to_string())
            .map_err(|failure| {
                explain_failure(&state, id, run.as_ref(), &failure);
                plain_error(&format!("export {id}"), &failure)
            });
        let _ = std::fs::remove_dir_all(&work_dir);
        let ok = outcome.is_ok();
        guard.finish(outcome);
        if ok {
            state.scan_requested.notify_one();
        }
    });
}

pub(super) async fn export(state: Shared, Json(body): Json<ExportBody>) -> Reply {
    let mut project = read_project(body.project).await?;
    if !ffmpeg_status(&state.0).await?.found {
        return Err(ApiError::bad(
            "ffmpeg isn't set up yet. Get it in Settings, under Editor.",
        ));
    }
    if let Some(running) = state.running_job(JobKind::Export) {
        return Err(export_busy(running));
    }
    let info = media_info(&state.0, &project.source).await?;
    let output = output_path(&state.0, &project);
    check_output(
        &project.source,
        &output,
        project.output.format,
        body.overwrite,
    )
    .await?;
    project.output.path = Some(output.clone());
    let source = project.source.clone();
    let pngs = decode_overlays(body.overlays)?;
    let (id, _) = state.exclusive_job(JobKind::Export).map_err(export_busy)?;
    state.describe_job(id, &source, &output);
    let work_dir = state.paths.exports_tmp().join(format!("job-{id}"));
    let start = ExportStart {
        id,
        project,
        info,
        pngs,
        work_dir: work_dir.clone(),
    };
    let job_state = Arc::clone(&state.0);
    match blocking(move || start_export(&job_state, start)).await {
        Ok(run) => {
            finish_export(Arc::clone(&state.0), id, run, work_dir);
            Ok(Json(json!({ "job": id })))
        }
        Err(err) => {
            let message = err.message().to_string();
            tracing::warn!("export {id} failed to start: {message}");
            state.job_finished(id, Err(message.clone()));
            Err(ApiError::bad(message))
        }
    }
}

pub(super) async fn fast_trim(state: Shared, Json(body): Json<ProjectBody>) -> Reply {
    let project = read_project(body.project).await?;
    if project.has_audio_edits() {
        return Err(ApiError::bad(
            "Turn off Fast trim to keep your audio edits.",
        ));
    }
    let output = output_path(&state.0, &project);
    check_output(&project.source, &output, OutFormat::Mp4, body.overwrite).await?;
    let editor = Arc::clone(&state.backends.editor);
    let path = blocking(move || {
        editor
            .fast_trim(&project.source, &output, project.trim)
            .map_err(|failure| plain_error("fast trim", &failure))
    })
    .await?;
    state.scan_requested.notify_one();
    Ok(Json(json!({ "path": path })))
}

pub(super) async fn jobs(state: Shared) -> Reply {
    let mut jobs = state.running_jobs();
    if state.scanning.load(Ordering::SeqCst) {
        jobs.push(JobView {
            id: 0,
            kind: JobKind::Scan,
            fraction: 0.0,
            state: JobState::Running,
            result: None,
            error: None,
            source: None,
            output: None,
            cpu_retry: false,
            details: None,
        });
    }
    Ok(Json(json!({ "jobs": jobs })))
}

pub(super) async fn job(state: Shared, Path(id): Path<u64>) -> Reply {
    let view = state
        .job(id)
        .ok_or_else(|| ApiError::gone("That job finished a while ago."))?;
    Ok(Json(json!({ "job": view })))
}

pub(super) async fn cancel_job(state: Shared, Path(id): Path<u64>) -> Reply {
    if !state.cancel_job(id) {
        return Err(ApiError::gone("That job finished a while ago."));
    }
    Ok(empty())
}
