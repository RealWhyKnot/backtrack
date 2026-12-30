use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use bt_audio::Device;
use bt_core::settings::Settings;
use bt_editor::whisper::{Hardware, Line, Pick, Status as WhisperStatus};
use bt_editor::{ExportEncoder, Failure, MediaInfo, OutFormat, Overlay, Playback, Project, Span};
use bt_library::import::{
    DetectedSource, ImportItem, ImportMode, ImportPlan, ImportProgress, ImportReport,
};
use bt_library::{Clip, ClipPatch, GameCount, Query, ScanReport};
use bt_video::Adapter;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportSourcesResponse {
    pub sources: Vec<DetectedSource>,
    pub ffmpeg_ready: bool,
}

pub trait LibraryApi: Send + Sync + 'static {
    fn list(&self, query: &Query) -> Result<Vec<Clip>, String>;
    fn games(&self) -> Result<Vec<GameCount>, String>;
    fn get(&self, id: i64) -> Result<Option<Clip>, String>;
    fn find_by_path(&self, path: &Path) -> Result<Option<Clip>, String>;
    fn update(&self, id: i64, patch: &ClipPatch) -> Result<Clip, String>;
    fn rename(&self, id: i64, title: &str) -> Result<Clip, String>;
    fn delete(&self, id: i64) -> Result<(), String>;
    fn thumbnail(&self, id: i64) -> Result<Option<Vec<u8>>, String>;
    fn set_thumbnail(&self, id: i64, image: &[u8]) -> Result<(), String>;
    fn load_project(&self, source: &Path) -> Result<Option<String>, String>;
    fn save_project(&self, source: &Path, json: &str) -> Result<(), String>;
    fn scan(&self, settings: &Settings) -> Result<ScanReport, String>;
    fn take_notice(&self) -> Result<Option<String>, String>;
    fn import_sources(&self, settings: &Settings) -> Result<ImportSourcesResponse, String>;
    fn import_plan(&self, settings: &Settings, items: &[ImportItem]) -> Result<ImportPlan, String>;
    fn import(
        &self,
        settings: &Settings,
        items: &[ImportItem],
        mode: ImportMode,
        progress: &dyn Fn(&ImportProgress),
        cancel: &AtomicBool,
    ) -> Result<ImportReport, String>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfmpegStatus {
    pub found: bool,
    pub version: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceStatus {
    pub ready: bool,
    pub download_bytes: u64,
    pub phrases: Vec<String>,
    pub commands: Vec<String>,
}

pub trait ExportRun: Send + Sync {
    fn cancel(&self);
    fn wait(&self) -> Result<PathBuf, Failure>;
    fn encoder(&self) -> Option<&ExportEncoder>;
}

pub trait EditorApi: Send + Sync + 'static {
    fn refresh(&self, settings: &Settings);
    fn ffmpeg(&self) -> FfmpegStatus;
    fn download_ffmpeg(
        &self,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<FfmpegStatus, String>;
    fn probe(&self, path: &Path) -> Result<MediaInfo, String>;
    fn playback(&self, info: &MediaInfo) -> Playback;
    fn prepare_preview(
        &self,
        info: &MediaInfo,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<PathBuf, String>;
    fn audio_track(&self, info: &MediaInfo, index: u32) -> Result<PathBuf, String>;
    fn peaks(&self, path: &Path, audio_index: u32, buckets: usize) -> Result<Vec<f32>, String>;
    fn thumbnail(&self, path: &Path, at: f64, width: u32) -> Result<Vec<u8>, String>;
    fn encoders(&self) -> Vec<ExportEncoder>;
    fn export(
        &self,
        project: &Project,
        info: &MediaInfo,
        overlays: &[Overlay],
        work_dir: &Path,
        on_progress: Box<dyn Fn(f64) + Send>,
    ) -> Result<Arc<dyn ExportRun>, String>;
    fn can_fast_trim(&self, project: &Project, info: &MediaInfo) -> bool;
    fn fast_trim(&self, source: &Path, output: &Path, span: Span) -> Result<PathBuf, Failure>;
    fn default_output_path(&self, source: &Path, format: OutFormat) -> PathBuf;
    fn whisper(&self, hardware: &Hardware) -> WhisperStatus;
    fn download_whisper(
        &self,
        pick: Pick,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<(), String>;
    fn transcribe(
        &self,
        info: &MediaInfo,
        speech: &Speech,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<Vec<Line>, String>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Speech {
    pub pick: Pick,
    pub tracks: Vec<u32>,
    pub audio_ranges: Vec<bt_editor::AudioRange>,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PickKind {
    Video,
    Videos,
    Folder,
    SaveVideo,
    SaveSubtitles,
    Program,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickRequest {
    pub kind: PickKind,
    #[serde(default)]
    pub start: Option<PathBuf>,
}

pub trait SystemInfo: Send + Sync + 'static {
    fn adapters(&self) -> Vec<Adapter>;
    fn memory(&self) -> u64;
    fn microphones(&self) -> Vec<Device>;
    fn playing_apps(&self) -> Vec<String>;
    fn process_loopback_supported(&self) -> bool;
    fn capture_supported(&self) -> bool;
    fn primary_screen(&self) -> Option<(u32, u32)>;
    fn fonts(&self) -> Vec<String>;
    fn pick(&self, request: &PickRequest) -> Option<PathBuf>;
    fn pick_many(&self, request: &PickRequest) -> Vec<PathBuf> {
        self.pick(request).into_iter().collect()
    }
    fn reveal(&self, path: &Path) -> Result<(), String>;
    fn open_support(&self) -> Result<(), String> {
        Ok(())
    }
    fn voice(&self) -> VoiceStatus;
    fn download_voice(
        &self,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<VoiceStatus, String>;
}

#[derive(Clone)]
pub struct Backends {
    pub library: Arc<dyn LibraryApi>,
    pub editor: Arc<dyn EditorApi>,
    pub system: Arc<dyn SystemInfo>,
}
