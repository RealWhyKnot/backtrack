use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use bt_core::file_cache::{FileStamp, WorkCache};
use bt_core::game::Candidate;
use bt_core::ipc::Event;
use bt_core::paths::AppPaths;
use bt_core::settings::Settings;
use bt_editor::MediaInfo;
use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore, broadcast};

use crate::RecorderLink;
use crate::backend::{Backends, ExportRun};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JobKind {
    #[serde(rename = "proxy")]
    Preview,
    Export,
    #[serde(rename = "download")]
    Ffmpeg,
    Scan,
    Import,
    Voice,
    Whisper,
    Subtitles,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum JobState {
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct JobView {
    pub id: u64,
    pub kind: JobKind,
    pub fraction: f64,
    pub state: JobState,
    pub result: Option<String>,
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<PathBuf>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cpu_retry: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

pub(crate) struct Job {
    pub view: JobView,
    preview_stamp: Option<FileStamp>,
    pub cancel: Arc<AtomicBool>,
    pub export: Option<Arc<dyn ExportRun>>,
    pub claimed: bool,
}

pub(crate) struct AppState {
    pub paths: AppPaths,
    pub link: Arc<dyn RecorderLink>,
    pub backends: Backends,
    pub token: String,
    pub port: u16,
    pub events: broadcast::Sender<Arc<str>>,
    pub jobs: Mutex<HashMap<u64, Job>>,
    job_done: Condvar,
    next_job: AtomicU64,
    pub candidates: Mutex<Option<Vec<Candidate>>>,
    pub clients: AtomicUsize,
    pub wake: Notify,
    pub scan_requested: Notify,
    pub scanning: AtomicBool,
    pub settings_write: Mutex<()>,
    media: WorkCache<FileStamp, MediaInfo>,
    clip_paths: Mutex<HashMap<i64, PathBuf>>,
    pub thumbnails: Arc<Semaphore>,
    pub waveforms: Arc<Semaphore>,
    pub fonts: OnceLock<Vec<String>>,
}

const KEEP_FINISHED_JOBS: usize = 32;
const KEEP_MEDIA_INFO: usize = 64;
const KEEP_CLIP_PATHS: usize = 512;
pub(crate) const INTERNAL_ERROR: &str =
    "Backtrack hit an unexpected error and couldn't finish this. Try again.";

pub(crate) struct JobGuard {
    state: Arc<AppState>,
    id: u64,
    finished: bool,
}

impl JobGuard {
    pub(crate) fn finish(mut self, outcome: Result<String, String>) {
        self.finished = true;
        self.state.job_finished(self.id, outcome);
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        if !self.finished {
            tracing::error!("job {} stopped without an outcome", self.id);
            self.state.job_finished(self.id, Err(INTERNAL_ERROR.into()));
        }
    }
}

impl AppState {
    pub(crate) fn new(
        paths: AppPaths,
        link: Arc<dyn RecorderLink>,
        backends: Backends,
        token: String,
        port: u16,
    ) -> AppState {
        let (events, _) = broadcast::channel(256);
        AppState {
            paths,
            link,
            backends,
            token,
            port,
            events,
            jobs: Mutex::new(HashMap::new()),
            job_done: Condvar::new(),
            next_job: AtomicU64::new(1),
            candidates: Mutex::new(None),
            clients: AtomicUsize::new(0),
            wake: Notify::new(),
            scan_requested: Notify::new(),
            scanning: AtomicBool::new(false),
            settings_write: Mutex::new(()),
            media: WorkCache::new(KEEP_MEDIA_INFO),
            clip_paths: Mutex::new(HashMap::new()),
            thumbnails: Arc::new(Semaphore::new(2)),
            waveforms: Arc::new(Semaphore::new(4)),
            fonts: OnceLock::new(),
        }
    }

    pub(crate) fn emit_json(&self, value: &Value) {
        let _ = self.events.send(Arc::from(value.to_string()));
    }

    pub(crate) fn push(&self, event: &Event) {
        if matches!(event, Event::Perf { .. }) {
            return;
        }
        if matches!(event, Event::LibraryChanged | Event::ClipSaved { .. }) {
            self.clip_paths.lock().clear();
        }
        if let Event::Candidates { candidates } = event {
            *self.candidates.lock() = Some(candidates.clone());
        }
        match serde_json::to_value(event) {
            Ok(mut value) => {
                if let (Event::Status { .. }, Some(map)) = (event, value.as_object_mut()) {
                    map.insert("running".into(), Value::Bool(true));
                }
                self.emit_json(&value);
            }
            Err(err) => tracing::warn!("couldn't serialize event: {err}"),
        }
    }

    pub(crate) fn push_recorder(&self, event: &Event) {
        self.push(event);
        if matches!(event, Event::ClipSaved { .. } | Event::LibraryChanged) {
            self.scan_requested.notify_one();
        }
    }

    pub(crate) fn status_json(&self) -> Value {
        match self.link.status() {
            Some(status) => json!({ "type": "status", "running": true, "status": status }),
            None => {
                json!({ "type": "status", "running": false, "status": bt_core::ipc::Status::default() })
            }
        }
    }

    pub(crate) fn settings(&self) -> Settings {
        Settings::load(&self.paths.settings()).unwrap_or_default()
    }

    fn with_jobs<Output>(&self, work: impl FnOnce(&mut HashMap<u64, Job>) -> Output) -> Output {
        work(&mut self.jobs.lock())
    }

    pub(crate) fn exclusive_job(&self, kind: JobKind) -> Result<(u64, Arc<AtomicBool>), u64> {
        self.exclusive(kind, None)
    }

    pub(crate) fn exclusive_job_for(
        &self,
        kind: JobKind,
        source: PathBuf,
    ) -> Result<(u64, Arc<AtomicBool>), u64> {
        self.exclusive(kind, Some(source))
    }

    fn exclusive(
        &self,
        kind: JobKind,
        source: Option<PathBuf>,
    ) -> Result<(u64, Arc<AtomicBool>), u64> {
        self.with_jobs(|jobs| {
            if let Some(running) = jobs
                .values()
                .find(|job| job.view.kind == kind && job.view.state == JobState::Running)
            {
                return Err(running.view.id);
            }
            Ok(self.insert_job(jobs, kind, None, source))
        })
    }

    pub(crate) fn guard_job(self: &Arc<Self>, id: u64) -> JobGuard {
        JobGuard {
            state: Arc::clone(self),
            id,
            finished: false,
        }
    }

    pub(crate) fn preview_job(&self, stamp: &FileStamp) -> (u64, Option<Arc<AtomicBool>>) {
        self.with_jobs(|jobs| {
            let running = jobs.values().find(|job| {
                job.view.kind == JobKind::Preview
                    && job.view.state == JobState::Running
                    && !job.cancel.load(Ordering::SeqCst)
                    && job.preview_stamp.as_ref() == Some(stamp)
            });
            if let Some(job) = running {
                return (job.view.id, None);
            }
            let (id, cancel) =
                self.insert_job(jobs, JobKind::Preview, None, Some(stamp.path.clone()));
            jobs.get_mut(&id)
                .expect("preview job was inserted")
                .preview_stamp = Some(stamp.clone());
            (id, Some(cancel))
        })
    }

    fn insert_job(
        &self,
        jobs: &mut HashMap<u64, Job>,
        kind: JobKind,
        export: Option<Arc<dyn ExportRun>>,
        source: Option<PathBuf>,
    ) -> (u64, Arc<AtomicBool>) {
        let id = self.next_job.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut finished: Vec<u64> = jobs
            .values()
            .filter(|job| job.view.state != JobState::Running)
            .map(|job| job.view.id)
            .collect();
        if finished.len() > KEEP_FINISHED_JOBS {
            finished.sort_unstable();
            for old in &finished[..finished.len() - KEEP_FINISHED_JOBS] {
                jobs.remove(old);
            }
        }
        jobs.insert(
            id,
            Job {
                view: JobView {
                    id,
                    kind,
                    fraction: 0.0,
                    state: JobState::Running,
                    result: None,
                    error: None,
                    source,
                    output: None,
                    cpu_retry: false,
                    details: None,
                },
                preview_stamp: None,
                cancel: Arc::clone(&cancel),
                export,
                claimed: false,
            },
        );
        (id, cancel)
    }

    pub(crate) fn cancel_all(&self) -> usize {
        let jobs = self.jobs.lock();
        let mut running = 0;
        for job in jobs
            .values()
            .filter(|job| job.view.state == JobState::Running)
        {
            job.cancel.store(true, Ordering::SeqCst);
            if let Some(run) = &job.export {
                run.cancel();
            }
            running += 1;
        }
        drop(jobs);
        running
    }

    pub(crate) fn wait_idle(&self, deadline: Instant) -> bool {
        let mut jobs = self.jobs.lock();
        while jobs.values().any(|job| job.view.state == JobState::Running) {
            if self.job_done.wait_until(&mut jobs, deadline).timed_out() {
                break;
            }
        }
        !jobs.values().any(|job| job.view.state == JobState::Running)
    }

    pub(crate) fn describe_job(&self, id: u64, source: &Path, output: &Path) {
        if let Some(job) = self.jobs.lock().get_mut(&id) {
            job.view.source = Some(source.to_path_buf());
            job.view.output = Some(output.to_path_buf());
        }
    }

    pub(crate) fn running_jobs(&self) -> Vec<JobView> {
        let mut views: Vec<JobView> = self
            .jobs
            .lock()
            .values()
            .filter(|job| job.view.state == JobState::Running)
            .map(|job| job.view.clone())
            .collect();
        views.sort_unstable_by_key(|view| view.id);
        views
    }

    pub(crate) fn attach_export(&self, id: u64, run: Arc<dyn ExportRun>) {
        if let Some(job) = self.jobs.lock().get_mut(&id) {
            if job.cancel.load(Ordering::SeqCst) {
                run.cancel();
            }
            job.export = Some(run);
        }
    }

    pub(crate) fn job_progress(&self, id: u64, fraction: f64) {
        let kind = self.with_jobs(|jobs| {
            let job = jobs.get_mut(&id)?;
            if job.view.state != JobState::Running {
                return None;
            }
            job.view.fraction = fraction.clamp(0.0, 1.0);
            Some(job.view.kind)
        });
        let Some(kind) = kind else { return };
        let fraction = fraction.clamp(0.0, 1.0);
        match kind {
            JobKind::Export => self.push(&Event::ExportProgress { job: id, fraction }),
            _ => self.emit_json(
                &json!({ "type": "job_progress", "job": id, "kind": kind, "fraction": fraction }),
            ),
        }
    }

    pub(crate) fn explain_failure(&self, id: u64, cpu_retry: bool, details: String) {
        if let Some(job) = self.jobs.lock().get_mut(&id) {
            job.view.cpu_retry = cpu_retry;
            job.view.details = Some(details);
        }
    }

    pub(crate) fn job_finished(&self, id: u64, outcome: Result<String, String>) {
        let finished = self.with_jobs(|jobs| {
            let job = jobs.get_mut(&id)?;
            let cancelled = job.cancel.load(Ordering::SeqCst);
            match &outcome {
                Ok(result) => {
                    job.view.state = JobState::Done;
                    job.view.fraction = 1.0;
                    job.view.result = Some(result.clone());
                }
                Err(error) => {
                    job.view.state = if cancelled {
                        JobState::Cancelled
                    } else {
                        JobState::Failed
                    };
                    job.view.error = Some(error.clone());
                }
            }
            job.export = None;
            self.job_done.notify_all();
            Some((
                job.view.kind,
                cancelled,
                job.view.cpu_retry,
                job.view.details.clone(),
            ))
        });
        let Some((kind, cancelled, cpu_retry, details)) = finished else {
            return;
        };
        match (kind, outcome) {
            (JobKind::Export, Ok(path)) => self.push(&Event::ExportDone { job: id, path }),
            (JobKind::Export, Err(_)) if cancelled => self.push(&Event::ExportFailed {
                job: id,
                error: "Export cancelled.".into(),
                cpu_retry: false,
                details: None,
            }),
            (JobKind::Export, Err(error)) => self.push(&Event::ExportFailed {
                job: id,
                error,
                cpu_retry,
                details,
            }),
            (_, Ok(result)) => {
                self.emit_json(&json!({ "type": "job_done", "job": id, "kind": kind, "result": result }));
            }
            (_, Err(error)) => self.emit_json(
                &json!({ "type": "job_failed", "job": id, "kind": kind, "error": error, "cancelled": cancelled }),
            ),
        }
    }

    pub(crate) fn cancel_job(&self, id: u64) -> bool {
        self.with_jobs(|jobs| {
            let Some(job) = jobs.get(&id) else {
                return false;
            };
            job.cancel.store(true, Ordering::SeqCst);
            if let Some(run) = &job.export {
                run.cancel();
            }
            true
        })
    }

    pub(crate) fn job(&self, id: u64) -> Option<JobView> {
        self.jobs.lock().get(&id).map(|job| job.view.clone())
    }

    pub(crate) fn running_source(&self, kind: JobKind) -> Option<(u64, Option<PathBuf>)> {
        self.jobs
            .lock()
            .values()
            .find(|job| job.view.kind == kind && job.view.state == JobState::Running)
            .map(|job| (job.view.id, job.view.source.clone()))
    }

    pub(crate) fn unclaimed(&self, kind: JobKind) -> Vec<(u64, Option<PathBuf>)> {
        let mut found: Vec<(u64, Option<PathBuf>)> = self
            .jobs
            .lock()
            .values()
            .filter(|job| job.view.kind == kind && job.view.state == JobState::Done && !job.claimed)
            .map(|job| (job.view.id, job.view.source.clone()))
            .collect();
        found.sort_unstable_by_key(|(id, _)| *id);
        found
    }

    pub(crate) fn claim(&self, id: u64, kind: JobKind) -> Option<String> {
        let mut jobs = self.jobs.lock();
        let job = jobs.get_mut(&id).filter(|job| {
            job.view.kind == kind && job.view.state == JobState::Done && !job.claimed
        })?;
        job.claimed = true;
        let result = job.view.result.clone();
        drop(jobs);
        result
    }

    pub(crate) fn running_job(&self, kind: JobKind) -> Option<u64> {
        self.jobs
            .lock()
            .values()
            .find(|job| job.view.kind == kind && job.view.state == JobState::Running)
            .map(|job| job.view.id)
    }

    pub(crate) fn probe(&self, stamp: &FileStamp) -> Result<MediaInfo, String> {
        self.media.get_or_run(stamp, || {
            let info = self.backends.editor.probe(&stamp.path)?;
            stamp.verify()?;
            Ok(info)
        })
    }

    pub(crate) fn cached_clip_path(&self, id: i64) -> Option<PathBuf> {
        self.clip_paths.lock().get(&id).cloned()
    }

    pub(crate) fn cache_clip_path(&self, id: i64, path: PathBuf) {
        let mut cache = self.clip_paths.lock();
        if cache.len() >= KEEP_CLIP_PATHS && !cache.contains_key(&id) {
            cache.clear();
        }
        cache.insert(id, path);
    }

    pub(crate) fn invalidate_clip_path(&self, id: i64) {
        self.clip_paths.lock().remove(&id);
    }

    pub(crate) fn media_url(path: &Path) -> String {
        format!(
            "/media/file?path={}",
            crate::util::percent_encode(&path.to_string_lossy())
        )
    }
}

pub(crate) struct Throttle {
    last: Mutex<(f64, Option<Instant>)>,
}

impl Throttle {
    pub(crate) fn new() -> Throttle {
        Throttle {
            last: Mutex::new((0.0, None)),
        }
    }

    pub(crate) fn ready(&self, fraction: f64) -> bool {
        let mut last = self.last.lock();
        let now = Instant::now();
        let due = match last.1 {
            None => true,
            Some(at) => {
                fraction >= 1.0
                    || (fraction - last.0 >= 0.005 && now - at >= Duration::from_millis(150))
            }
        };
        if due {
            *last = (fraction, Some(now));
        }
        due
    }
}
