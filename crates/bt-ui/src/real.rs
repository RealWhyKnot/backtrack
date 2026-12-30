#[path = "convert.rs"]
mod convert;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use bt_audio::Device;
use bt_core::paths::AppPaths;
use bt_core::settings::Settings;
use bt_editor::whisper::{Hardware, Line, Pick, Status as WhisperStatus};
use bt_editor::{
    ExportCancel, ExportEncoder, ExportJob, Failure, Ffmpeg, MediaInfo, OutFormat, Overlay,
    Playback, Project, Span,
};
use bt_library::import::{
    ImportItem, ImportMode, ImportPlan, ImportProgress, ImportReport, RealFiles, Runner,
    discover_sources, plan_with,
};
use bt_library::{Clip, ClipPatch, GameCount, Library, MediaFacts, Probe, Query, ScanReport};
use bt_num::saturate;
use bt_video::Adapter;
use parking_lot::{Condvar, Mutex};

use crate::backend::{
    Backends, EditorApi, ExportRun, FfmpegStatus, ImportSourcesResponse, LibraryApi, PickRequest,
    Speech, SystemInfo, VoiceStatus,
};
use convert::FfmpegClipConverter;

const NO_FFMPEG: &str = "ffmpeg isn't set up yet. Get it in Settings, under Editor.";
const NO_WHISPER: &str = "Download the speech model before making subtitles.";

enum Discovery {
    Pending,
    Ready(Option<Ffmpeg>),
}

struct FfmpegSlot {
    current: Mutex<Discovery>,
    ready: Condvar,
}

impl FfmpegSlot {
    fn warm(discover: impl FnOnce() -> Option<Ffmpeg> + Send + 'static) -> Arc<Self> {
        let slot = Arc::new(Self {
            current: Mutex::new(Discovery::Pending),
            ready: Condvar::new(),
        });
        let worker = Arc::clone(&slot);
        let spawned = std::thread::Builder::new()
            .name("bt-ui-ffmpeg".into())
            .spawn(move || {
                let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(discover))
                    .unwrap_or_else(|_| {
                        tracing::warn!("FFmpeg discovery panicked");
                        None
                    });
                worker.finish_startup(found);
            });
        if let Err(err) = spawned {
            tracing::warn!("couldn't start FFmpeg discovery: {err}");
            slot.finish_startup(None);
        }
        slot
    }

    fn finish_startup(&self, found: Option<Ffmpeg>) {
        let mut current = self.current.lock();
        if matches!(*current, Discovery::Pending) {
            *current = Discovery::Ready(found);
            drop(current);
            self.ready.notify_all();
        }
    }

    fn get(&self) -> Option<Ffmpeg> {
        let mut current = self.current.lock();
        loop {
            match &*current {
                Discovery::Pending => self.ready.wait(&mut current),
                Discovery::Ready(ffmpeg) => return ffmpeg.clone(),
            }
        }
    }

    fn replace(&self, found: Option<Ffmpeg>) {
        *self.current.lock() = Discovery::Ready(found);
        self.ready.notify_all();
    }
}

pub(crate) fn backends(paths: &AppPaths) -> Result<Backends, String> {
    paths
        .ensure()
        .map_err(|err| format!("Couldn't create {}: {err}", paths.data.display()))?;
    let settings_path = paths.settings();
    let directory = paths.ffmpeg_dir();
    let ffmpeg = FfmpegSlot::warm(move || {
        let settings = Settings::load(&settings_path).unwrap_or_default();
        Ffmpeg::locate(&settings.editor.ffmpeg, &directory)
    });
    let peaks = Arc::new(bt_editor::PeaksCache::new(paths.proxies().join("peaks")));
    let editor = RealEditor {
        paths: paths.clone(),
        ffmpeg: Arc::clone(&ffmpeg),
        probing: Mutex::new(()),
        peaks: Arc::clone(&peaks),
    };
    sweep_temp(paths, peaks);
    let library = Library::open(&paths.library_db())
        .map_err(|err| format!("Couldn't open the library: {err}"))?;
    Ok(Backends {
        library: Arc::new(RealLibrary {
            library,
            scanning: Mutex::new(()),
            ffmpeg,
        }),
        editor: Arc::new(editor),
        system: Arc::new(RealSystem {
            voice_dir: paths.voice_dir(),
        }),
    })
}

fn sweep_temp(paths: &AppPaths, peaks: Arc<bt_editor::PeaksCache>) {
    let paths = paths.clone();
    let spawned = std::thread::Builder::new()
        .name("bt-ui-sweep".into())
        .spawn(move || {
            let pruned =
                bt_editor::prune_previews(&paths.proxies(), bt_editor::PREVIEW_CACHE, None);
            if pruned.files > 0 {
                tracing::info!(
                    "removed {} old previews ({} bytes)",
                    pruned.files,
                    pruned.bytes
                );
            }
            peaks.prune();
            let swept = bt_editor::remove_leftovers(&paths);
            if swept.files > 0 {
                tracing::info!(
                    "removed {} leftover temp files ({} bytes)",
                    swept.files,
                    swept.bytes
                );
            }
            bt_editor::whisper::clean_leftovers(&paths.whisper_dir());
        });
    if let Err(err) = spawned {
        tracing::warn!("couldn't start the temp file sweep: {err}");
    }
}

pub(crate) struct RealLibrary {
    library: Library,
    scanning: Mutex<()>,
    ffmpeg: Arc<FfmpegSlot>,
}

fn text(err: impl std::fmt::Display) -> String {
    err.to_string()
}

enum FfmpegSource {
    Slot(Arc<FfmpegSlot>),
    Lazy {
        configured: String,
        directory: PathBuf,
        found: OnceLock<Option<Ffmpeg>>,
    },
}

impl FfmpegSource {
    fn get(&self) -> Option<Ffmpeg> {
        match self {
            Self::Slot(slot) => slot.get(),
            Self::Lazy {
                configured,
                directory,
                found,
            } => found
                .get_or_init(|| Ffmpeg::locate(configured, directory))
                .clone(),
        }
    }
}

struct FfprobeFacts(FfmpegSource);

impl Probe for FfprobeFacts {
    fn probe(&self, path: &Path) -> Option<MediaFacts> {
        let info = bt_editor::probe_native(path)
            .or_else(|| bt_editor::probe(self.0.get().as_ref()?, path).ok())?;
        Some(MediaFacts {
            duration: info.duration,
            width: info.width,
            height: info.height,
            fps: info.fps,
            codec: info.video_codec,
            audio_tracks: saturate::<u32, _>(info.audio.len()),
        })
    }
}

impl LibraryApi for RealLibrary {
    fn list(&self, query: &Query) -> Result<Vec<Clip>, String> {
        self.library.list(query).map_err(text)
    }
    fn games(&self) -> Result<Vec<GameCount>, String> {
        self.library.games().map_err(text)
    }
    fn get(&self, id: i64) -> Result<Option<Clip>, String> {
        self.library.get(id).map_err(text)
    }
    fn find_by_path(&self, path: &Path) -> Result<Option<Clip>, String> {
        self.library.find_by_path(path).map_err(text)
    }
    fn update(&self, id: i64, patch: &ClipPatch) -> Result<Clip, String> {
        self.library.update(id, patch).map_err(text)
    }
    fn rename(&self, id: i64, title: &str) -> Result<Clip, String> {
        self.library.rename_file(id, title).map_err(text)
    }
    fn delete(&self, id: i64) -> Result<(), String> {
        self.library.delete(id, true).map_err(text)
    }
    fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>, String> {
        self.library.thumbnail(id).map_err(text)
    }
    fn set_thumbnail(&self, id: i64, image: &[u8]) -> Result<(), String> {
        self.library.set_thumbnail(id, image).map_err(text)
    }
    fn load_project(&self, source: &Path) -> Result<Option<String>, String> {
        self.library.load_project(source).map_err(text)
    }
    fn save_project(&self, source: &Path, json: &str) -> Result<(), String> {
        self.library.save_project(source, json).map_err(text)
    }
    fn scan(&self, settings: &Settings) -> Result<ScanReport, String> {
        let probe = FfprobeFacts(FfmpegSource::Slot(Arc::clone(&self.ffmpeg)));
        let watch: Vec<PathBuf> = settings
            .library
            .watch_folders
            .iter()
            .map(PathBuf::from)
            .collect();
        let _scanning = self.scanning.lock();
        self.library
            .scan(&settings.library.clips_dir(), &watch, &probe)
            .map_err(text)
    }
    fn take_notice(&self) -> Result<Option<String>, String> {
        self.library.take_notice().map_err(text)
    }
    fn import_sources(&self, settings: &Settings) -> Result<ImportSourcesResponse, String> {
        let sources = discover_sources(&settings.library.clips_dir());
        let ffmpeg_ready = self.ffmpeg.get().is_some();
        Ok(ImportSourcesResponse {
            sources,
            ffmpeg_ready,
        })
    }
    fn import_plan(&self, settings: &Settings, items: &[ImportItem]) -> Result<ImportPlan, String> {
        let converter = FfmpegClipConverter::new(self.ffmpeg.get().map(|ff| ff.exe));
        plan_with(
            &self.library,
            &settings.library.clips_dir(),
            items,
            &converter,
        )
    }
    fn import(
        &self,
        settings: &Settings,
        items: &[ImportItem],
        mode: ImportMode,
        progress: &dyn Fn(&ImportProgress),
        cancel: &AtomicBool,
    ) -> Result<ImportReport, String> {
        let ff = self.ffmpeg.get();
        let converter = FfmpegClipConverter::new(ff.as_ref().map(|found| found.exe.clone()));
        let probe = FfprobeFacts(FfmpegSource::Slot(Arc::clone(&self.ffmpeg)));
        let _scanning = self.scanning.lock();
        Runner {
            catalog: &self.library,
            probe: &probe,
            files: &RealFiles,
            cancel,
            progress,
        }
        .run_with(&settings.library.clips_dir(), items, mode, &converter)
    }
}

#[must_use]
pub fn media_probe(paths: &AppPaths, settings: &Settings) -> Box<dyn Probe> {
    Box::new(FfprobeFacts(FfmpegSource::Lazy {
        configured: settings.editor.ffmpeg.clone(),
        directory: paths.ffmpeg_dir(),
        found: OnceLock::new(),
    }))
}

pub fn prepare_clip(
    paths: &AppPaths,
    settings: &Settings,
    path: &Path,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let ff = Ffmpeg::locate(&settings.editor.ffmpeg, &paths.ffmpeg_dir())
        .ok_or_else(|| NO_FFMPEG.to_string())?;
    let info = bt_editor::probe(&ff, path)?;
    bt_editor::prepare_preview(&ff, &info, &paths.proxies(), &|_| {}, cancel).map(|_| ())
}

pub(crate) struct RealEditor {
    paths: AppPaths,
    ffmpeg: Arc<FfmpegSlot>,
    probing: Mutex<()>,
    peaks: Arc<bt_editor::PeaksCache>,
}

impl RealEditor {
    fn need(&self) -> Result<Ffmpeg, String> {
        self.ffmpeg.get().ok_or_else(|| NO_FFMPEG.to_string())
    }
}

fn status_of(ff: Option<&Ffmpeg>) -> FfmpegStatus {
    match ff {
        Some(ff) => FfmpegStatus {
            found: true,
            version: ff.version.clone(),
            path: ff.exe.display().to_string(),
        },
        None => FfmpegStatus::default(),
    }
}

pub(crate) fn settle(
    result: Result<PathBuf, Failure>,
    cancelled: bool,
) -> Result<PathBuf, Failure> {
    match result {
        Err(_) if cancelled => Err(Failure::Canceled),
        other => other,
    }
}

struct RealExport {
    job: Mutex<Option<ExportJob>>,
    canceller: ExportCancel,
    cancelled: AtomicBool,
    encoder: Option<ExportEncoder>,
}

impl ExportRun for RealExport {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.canceller.cancel();
    }

    fn wait(&self) -> Result<PathBuf, Failure> {
        let job = self
            .job
            .lock()
            .take()
            .ok_or_else(|| Failure::other("The export already finished."))?;
        settle(job.wait(), self.cancelled.load(Ordering::SeqCst))
    }

    fn encoder(&self) -> Option<&ExportEncoder> {
        self.encoder.as_ref()
    }
}

impl EditorApi for RealEditor {
    fn refresh(&self, settings: &Settings) {
        self.ffmpeg.replace(Ffmpeg::locate(
            &settings.editor.ffmpeg,
            &self.paths.ffmpeg_dir(),
        ));
    }

    fn ffmpeg(&self) -> FfmpegStatus {
        status_of(self.ffmpeg.get().as_ref())
    }

    fn download_ffmpeg(
        &self,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<FfmpegStatus, String> {
        let ff = Ffmpeg::download(&self.paths.ffmpeg_dir(), progress, cancel)?;
        let status = status_of(Some(&ff));
        self.ffmpeg.replace(Some(ff));
        Ok(status)
    }

    fn probe(&self, path: &Path) -> Result<MediaInfo, String> {
        if let Some(info) = bt_editor::probe_native(path) {
            return Ok(info);
        }
        bt_editor::probe(&self.need()?, path)
    }

    fn playback(&self, info: &MediaInfo) -> Playback {
        bt_editor::playback_for(info)
    }

    fn prepare_preview(
        &self,
        info: &MediaInfo,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<PathBuf, String> {
        bt_editor::prepare_preview(&self.need()?, info, &self.paths.proxies(), progress, cancel)
    }

    fn audio_track(&self, info: &MediaInfo, index: u32) -> Result<PathBuf, String> {
        bt_editor::prepare_audio_track(&self.need()?, info, index, &self.paths.proxies())
    }

    fn peaks(&self, path: &Path, audio_index: u32, buckets: usize) -> Result<Vec<f32>, String> {
        self.peaks.get_or_decode(path, audio_index, buckets, || {
            if let Some(native) = bt_editor::peaks_native(path, audio_index, buckets) {
                return Ok(native);
            }
            bt_editor::peaks(&self.need()?, path, audio_index, buckets)
        })
    }

    fn thumbnail(&self, path: &Path, at: f64, width: u32) -> Result<Vec<u8>, String> {
        if let Some(native) = bt_editor::thumbnail_native(path, at, width) {
            return Ok(native);
        }
        bt_editor::thumbnail(&self.need()?, path, at, width)
    }

    fn encoders(&self) -> Vec<ExportEncoder> {
        let Some(ff) = self.ffmpeg.get() else {
            return Vec::new();
        };
        let _probing = self.probing.lock();
        bt_editor::export_encoders(&ff, &self.paths.ffmpeg_dir())
    }

    fn export(
        &self,
        project: &Project,
        info: &MediaInfo,
        overlays: &[Overlay],
        work_dir: &Path,
        on_progress: Box<dyn Fn(f64) + Send>,
    ) -> Result<Arc<dyn ExportRun>, String> {
        let ff = self.need()?;
        let cache_dir = self.paths.ffmpeg_dir();
        let plan = {
            let _probing = self.probing.lock();
            let encoders = bt_editor::export_encoders(&ff, &cache_dir);
            let mut plan = bt_editor::plan_export(project, info, overlays, &encoders, work_dir)?;
            if let Some(name) = plan
                .encoder
                .as_ref()
                .filter(|enc| enc.hardware)
                .map(|enc| enc.name.clone())
                && let Some(fresh) = bt_editor::recheck_encoder(&ff, &cache_dir, &name)
            {
                plan = bt_editor::plan_export(project, info, overlays, &fresh, work_dir)?;
            }
            plan
        };
        let encoder = plan.encoder.clone();
        let job = ExportJob::start(&ff, plan, on_progress);
        Ok(Arc::new(RealExport {
            canceller: job.canceller(),
            job: Mutex::new(Some(job)),
            cancelled: AtomicBool::new(false),
            encoder,
        }))
    }

    fn can_fast_trim(&self, project: &Project, info: &MediaInfo) -> bool {
        bt_editor::can_fast_trim(project, info)
    }

    fn fast_trim(&self, source: &Path, output: &Path, span: Span) -> Result<PathBuf, Failure> {
        bt_editor::fast_trim(source, output, span)
    }

    fn default_output_path(&self, source: &Path, format: OutFormat) -> PathBuf {
        bt_editor::default_output_path(source, format)
    }

    fn whisper(&self, hardware: &Hardware) -> WhisperStatus {
        bt_editor::whisper::status(&self.paths.whisper_dir(), hardware)
    }

    fn download_whisper(
        &self,
        pick: Pick,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        bt_editor::whisper::download(&self.paths.whisper_dir(), pick, progress, cancel).map(|_| ())
    }

    fn transcribe(
        &self,
        info: &MediaInfo,
        speech: &Speech,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<Vec<Line>, String> {
        let ff = self.need()?;
        let whisper =
            bt_editor::whisper::locate(&self.paths.whisper_dir(), speech.pick).ok_or(NO_WHISPER)?;
        let request = bt_editor::whisper::Request {
            info,
            tracks: &speech.tracks,
            audio_ranges: &speech.audio_ranges,
            span: speech.span,
        };
        bt_editor::whisper::transcribe(
            &ff,
            &whisper,
            &request,
            &self.paths.proxies(),
            progress,
            cancel,
        )
    }
}

pub(crate) struct RealSystem {
    voice_dir: PathBuf,
}

impl SystemInfo for RealSystem {
    fn adapters(&self) -> Vec<Adapter> {
        bt_video::adapters()
    }
    fn memory(&self) -> u64 {
        crate::win::memory()
    }
    fn microphones(&self) -> Vec<Device> {
        bt_audio::microphones()
    }
    fn playing_apps(&self) -> Vec<String> {
        bt_audio::playing_apps()
    }

    fn process_loopback_supported(&self) -> bool {
        bt_audio::process_loopback_supported()
    }
    fn capture_supported(&self) -> bool {
        bt_video::capture_supported()
    }
    fn primary_screen(&self) -> Option<(u32, u32)> {
        crate::win::primary_screen()
    }
    fn fonts(&self) -> Vec<String> {
        crate::win::font_families()
    }
    fn pick(&self, request: &PickRequest) -> Option<PathBuf> {
        crate::win::pick(request).into_iter().next()
    }
    fn pick_many(&self, request: &PickRequest) -> Vec<PathBuf> {
        crate::win::pick(request)
    }
    fn reveal(&self, path: &Path) -> Result<(), String> {
        crate::win::reveal(path)
    }
    fn open_support(&self) -> Result<(), String> {
        crate::win::open_support()
    }
    fn voice(&self) -> VoiceStatus {
        VoiceStatus {
            ready: bt_voice::locate(&self.voice_dir).is_some(),
            download_bytes: bt_voice::DOWNLOAD_BYTES,
            phrases: bt_voice::EXAMPLES
                .iter()
                .map(std::string::ToString::to_string)
                .collect(),
            commands: bt_voice::commands(),
        }
    }
    fn download_voice(
        &self,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<VoiceStatus, String> {
        bt_voice::download(&self.voice_dir, progress, cancel)?;
        Ok(self.voice())
    }
}
