mod download;
mod drivers;
mod encoders;
mod failure;
mod format;
mod job;
mod leftovers;
mod locate;
mod media;
mod media_cache;
mod peaks_cache;
mod plan;
mod proc;
mod project;
mod tracks;
mod turn;
pub mod whisper;
mod win_media;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use bt_core::settings::{EncodeDevice, Quality};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    #[serde(rename = "x")]
    pub left: f64,
    #[serde(rename = "y")]
    pub top: f64,
    #[serde(rename = "w")]
    pub width: f64,
    #[serde(rename = "h")]
    pub height: f64,
}

impl Default for Rect {
    fn default() -> Self {
        Rect {
            left: 0.0,
            top: 0.0,
            width: 1.0,
            height: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    Linear,
    #[default]
    Smooth,
    Hold,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ZoomKey {
    #[serde(rename = "t")]
    pub time: f64,
    pub rect: Rect,
    pub ease: Ease,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextLayer {
    pub id: String,
    pub text: String,
    pub font: String,
    pub size: f64,
    pub color: String,
    pub bold: bool,
    pub outline: f64,
    pub outline_color: String,
    pub shadow: bool,
    pub align: Align,
    #[serde(rename = "x")]
    pub left: f64,
    #[serde(rename = "y")]
    pub top: f64,
    pub start: f64,
    pub end: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub subtitle: bool,
}

impl Default for TextLayer {
    fn default() -> Self {
        TextLayer {
            id: String::new(),
            text: String::new(),
            font: "Segoe UI".into(),
            size: 0.08,
            color: "#ffffff".into(),
            bold: true,
            outline: 0.08,
            outline_color: "#000000".into(),
            shadow: true,
            align: Align::Center,
            left: 0.5,
            top: 0.85,
            start: 0.0,
            end: 0.0,
            fade_in: 0.2,
            fade_out: 0.2,
            subtitle: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioEdit {
    pub index: u32,
    pub volume: f32,
    pub mute: bool,
}

impl Default for AudioEdit {
    fn default() -> Self {
        AudioEdit {
            index: 0,
            volume: 1.0,
            mute: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioRange {
    pub track: u32,
    pub start: f64,
    pub end: f64,
    pub volume: f32,
    #[serde(default)]
    pub fade_down: f64,
    #[serde(default)]
    pub fade_up: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutCodec {
    #[default]
    H264,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutFormat {
    #[default]
    Mp4,
    Webm,
    Gif,
    Mp3,
    Wav,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    pub format: OutFormat,
    pub height: Option<u32>,
    pub aspect: Option<(u32, u32)>,
    pub fps: Option<u32>,
    pub codec: OutCodec,
    pub quality: Quality,
    pub target_mb: Option<f64>,
    pub device: EncodeDevice,
    pub path: Option<PathBuf>,
}

impl Default for Output {
    fn default() -> Self {
        Output {
            format: OutFormat::Mp4,
            height: None,
            aspect: None,
            fps: None,
            codec: OutCodec::H264,
            quality: Quality::High,
            target_mb: None,
            device: EncodeDevice::Auto,
            path: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub version: u32,
    pub source: PathBuf,
    pub trim: Span,
    pub cuts: Vec<Span>,
    pub speed: f64,
    pub rotation: u16,
    pub flip_x: bool,
    pub flip_y: bool,
    pub crop: Option<Rect>,
    pub zoom: Vec<ZoomKey>,
    pub texts: Vec<TextLayer>,
    pub audio: Vec<AudioEdit>,
    pub audio_ranges: Vec<AudioRange>,
    pub fade_in: f64,
    pub fade_out: f64,
    pub output: Output,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            version: 1,
            source: PathBuf::new(),
            trim: Span::default(),
            cuts: Vec::new(),
            speed: 1.0,
            rotation: 0,
            flip_x: false,
            flip_y: false,
            crop: None,
            zoom: Vec::new(),
            texts: Vec::new(),
            audio: Vec::new(),
            audio_ranges: Vec::new(),
            fade_in: 0.0,
            fade_out: 0.0,
            output: Output::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ffmpeg {
    #[serde(rename = "ffmpeg")]
    pub exe: PathBuf,
    pub ffprobe: PathBuf,
    pub version: String,
}

impl Ffmpeg {
    #[must_use]
    pub fn locate(configured: &str, app_ffmpeg_dir: &Path) -> Option<Ffmpeg> {
        locate::locate(configured, app_ffmpeg_dir)
    }

    pub fn download(
        app_ffmpeg_dir: &Path,
        progress: &dyn Fn(f64),
        cancel: &AtomicBool,
    ) -> Result<Ffmpeg, String> {
        download::download(app_ffmpeg_dir, progress, cancel)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioStreamInfo {
    pub index: u32,
    pub codec: String,
    pub channels: u32,
    pub sample_rate: u32,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub container: String,
    pub size: u64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub video_codec: String,
    pub pixel_format: String,
    pub audio: Vec<AudioStreamInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Playback {
    Direct,
    Remux,
    Proxy,
}

#[must_use]
pub fn probe_native(path: &Path) -> Option<MediaInfo> {
    media::probe_native(path)
}

pub fn probe(ff: &Ffmpeg, path: &Path) -> Result<MediaInfo, String> {
    media::probe(ff, path)
}

#[must_use]
pub fn playback_for(info: &MediaInfo) -> Playback {
    media::playback_for(info)
}

pub fn prepare_preview(
    ff: &Ffmpeg,
    info: &MediaInfo,
    cache_dir: &Path,
    progress: &dyn Fn(f64),
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    media::prepare_preview(ff, info, cache_dir, progress, cancel)
}

pub fn prepare_audio_track(
    ff: &Ffmpeg,
    info: &MediaInfo,
    index: u32,
    cache_dir: &Path,
) -> Result<PathBuf, String> {
    tracks::prepare_audio_track(ff, info, index, cache_dir)
}

pub use bt_core::temp::Swept;
pub use failure::Failure;
pub use media_cache::{CacheLimits, PREVIEW_CACHE, Pruned};
pub use peaks_cache::PeaksCache;

#[must_use]
pub fn remove_leftovers(paths: &bt_core::paths::AppPaths) -> Swept {
    leftovers::remove_leftovers(paths)
}

#[must_use]
pub fn prune_previews(cache_dir: &Path, limits: CacheLimits, keep: Option<&Path>) -> Pruned {
    media_cache::prune_cache(cache_dir, limits, keep, usize::MAX)
}

#[must_use]
pub fn peaks_native(path: &Path, audio_index: u32, buckets: usize) -> Option<Vec<f32>> {
    media::peaks_native(path, audio_index, buckets)
}

pub fn peaks(
    ff: &Ffmpeg,
    path: &Path,
    audio_index: u32,
    buckets: usize,
) -> Result<Vec<f32>, String> {
    media::peaks(ff, path, audio_index, buckets)
}

#[must_use]
pub fn thumbnail_native(path: &Path, at: f64, width: u32) -> Option<Vec<u8>> {
    media::thumbnail_native(path, at, width)
}

pub fn thumbnail(ff: &Ffmpeg, path: &Path, at: f64, width: u32) -> Result<Vec<u8>, String> {
    media::thumbnail(ff, path, at, width)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportEncoder {
    pub name: String,
    pub codec: OutCodec,
    pub hardware: bool,
    pub label: String,
}

#[must_use]
pub fn export_encoders(ff: &Ffmpeg, cache_dir: &Path) -> Vec<ExportEncoder> {
    encoders::export_encoders(ff, cache_dir)
}

#[must_use]
pub fn recheck_encoder(ff: &Ffmpeg, cache_dir: &Path, name: &str) -> Option<Vec<ExportEncoder>> {
    encoders::recheck(ff, cache_dir, name)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Overlay {
    pub layer_id: String,
    pub png: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExportPlan {
    pub passes: Vec<Vec<String>>,
    pub source: PathBuf,
    pub output: PathBuf,
    pub duration: f64,
    pub encoder: Option<ExportEncoder>,
    pub partial: PathBuf,
    pub work_files: Vec<(PathBuf, String)>,
    pub temp_files: Vec<PathBuf>,
    pub size_limit: Option<u64>,
}

pub fn plan_export(
    project: &Project,
    info: &MediaInfo,
    overlays: &[Overlay],
    encoders: &[ExportEncoder],
    work_dir: &Path,
) -> Result<ExportPlan, String> {
    plan::plan_export(project, info, overlays, encoders, work_dir)
}

pub fn export_encoder(
    output: &Output,
    encoders: &[ExportEncoder],
) -> Result<Option<ExportEncoder>, String> {
    plan::export_encoder(output, encoders)
}

#[must_use]
pub fn can_fast_trim(project: &Project, info: &MediaInfo) -> bool {
    job::can_fast_trim(project, info)
}

pub fn fast_trim(source: &Path, output: &Path, span: Span) -> Result<PathBuf, Failure> {
    job::fast_trim(source, output, span)
}

#[must_use]
pub fn default_output_path(source: &Path, format: OutFormat) -> PathBuf {
    job::default_output_path(source, format)
}

pub fn check_output(source: &Path, output: &Path, format: OutFormat) -> Result<(), String> {
    job::check_output(source, output, format)
}

pub struct ExportJob {
    runner: job::Runner,
}

#[derive(Clone)]
pub struct ExportCancel {
    flag: std::sync::Arc<AtomicBool>,
}

impl ExportCancel {
    pub fn cancel(&self) {
        self.flag.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl ExportJob {
    #[must_use]
    pub fn start(ff: &Ffmpeg, plan: ExportPlan, on_progress: Box<dyn Fn(f64) + Send>) -> ExportJob {
        ExportJob {
            runner: job::Runner::start(ff, plan, on_progress),
        }
    }

    pub fn cancel(&self) {
        self.runner.cancel();
    }

    #[must_use]
    pub fn canceller(&self) -> ExportCancel {
        ExportCancel {
            flag: self.runner.cancel_flag(),
        }
    }

    pub fn wait(self) -> Result<PathBuf, Failure> {
        self.runner.wait()
    }
}
