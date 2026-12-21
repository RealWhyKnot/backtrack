mod debug;
mod extra_apps;
mod files;
pub use debug::{DEBUG_ENV, DebugMode, debug_by_default, parse_debug_override};
pub use extra_apps::{normalize_app_name, normalize_extra_apps};
mod hotkey;

use std::path::{Path, PathBuf};

use bt_num::{float_to_int, saturate};
use serde::{Deserialize, Serialize};

use files::keep_good;
pub use files::{BAD_COPIES, Loaded, bad_copies};
pub use hotkey::{HotkeySpec, Modifier, Modifiers, parse_hotkey};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub version: u32,
    pub general: General,
    pub capture: Capture,
    pub encoder: Encoder,
    pub buffer: Buffer,
    pub audio: Audio,
    pub hotkeys: Hotkeys,
    pub voice: Voice,
    pub detection: Detection,
    pub library: Library,
    pub editor: Editor,
    pub updates: Updates,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            version: 1,
            general: General::default(),
            capture: Capture::default(),
            encoder: Encoder::default(),
            buffer: Buffer::default(),
            audio: Audio::default(),
            hotkeys: Hotkeys::default(),
            voice: Voice::default(),
            detection: Detection::default(),
            library: Library::default(),
            editor: Editor::default(),
            updates: Updates::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Beta,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    pub check: bool,
    pub channel: UpdateChannel,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            check: true,
            channel: UpdateChannel::Stable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub start_with_windows: bool,
    #[serde(flatten)]
    pub save_feedback: SaveFeedback,
    pub first_run_done: bool,
    pub debug: Option<bool>,
}

impl Default for General {
    fn default() -> Self {
        General {
            start_with_windows: true,
            save_feedback: SaveFeedback::default(),
            first_run_done: false,
            debug: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveFeedback {
    pub notify_on_save: bool,
    pub save_sound: bool,
    pub open_library_after_save: bool,
}

impl Default for SaveFeedback {
    fn default() -> Self {
        SaveFeedback {
            notify_on_save: true,
            save_sound: true,
            open_library_after_save: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    Game,
    Desktop,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureTarget {
    Window,
    Monitor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    #[serde(rename = "native")]
    Native,
    #[serde(rename = "2160p")]
    P2160,
    #[serde(rename = "1440p")]
    P1440,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "720p")]
    P720,
}

impl Resolution {
    #[must_use]
    pub fn max_height(self) -> Option<u32> {
        match self {
            Resolution::Native => None,
            Resolution::P2160 => Some(2160),
            Resolution::P1440 => Some(1440),
            Resolution::P1080 => Some(1080),
            Resolution::P720 => Some(720),
        }
    }

    #[must_use]
    pub fn fit(self, width: u32, height: u32) -> (u32, u32) {
        let even = |dim: u32| dim.max(2) & !1;
        match self.max_height() {
            Some(max) if height > max => {
                let scaled_width = saturate::<u32, _>(
                    u64::from(width) * u64::from(max) / u64::from(height.max(1)),
                );
                (even(scaled_width), even(max))
            }
            _ => (even(width), even(height)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub mode: CaptureMode,
    pub target: CaptureTarget,
    pub fps: u32,
    pub resolution: Resolution,
    #[serde(rename = "capture_cursor")]
    pub cursor: bool,
    pub restore_minimized: bool,
}

impl Default for Capture {
    fn default() -> Self {
        Capture {
            mode: CaptureMode::Game,
            target: CaptureTarget::Window,
            fps: 60,
            resolution: Resolution::Native,
            cursor: false,
            restore_minimized: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodecChoice {
    Auto,
    H264,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncodeDevice {
    Auto,
    Gpu,
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Low,
    Medium,
    High,
    Ultra,
}

impl Quality {
    #[must_use]
    pub fn bitrate(self, width: u32, height: u32, fps: u32, efficient_codec: bool) -> u32 {
        let bpp = match self {
            Quality::Low => 0.05,
            Quality::Medium => 0.08,
            Quality::High => 0.12,
            Quality::Ultra => 0.18,
        };
        let fps = f64::from(fps.clamp(24, 240));
        let fps_factor = (60.0 / fps).sqrt();
        let mut rate = f64::from(width) * f64::from(height) * fps * bpp * fps_factor;
        if efficient_codec {
            rate *= 0.7;
        }
        float_to_int::<u32, _>(rate.clamp(2_000_000.0, 150_000_000.0))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Encoder {
    pub device: EncodeDevice,
    pub adapter: String,
    pub codec: CodecChoice,
    pub quality: Quality,
    pub keyframe_interval_s: u32,
}

impl Default for Encoder {
    fn default() -> Self {
        Encoder {
            device: EncodeDevice::Auto,
            adapter: String::new(),
            codec: CodecChoice::Auto,
            quality: Quality::High,
            keyframe_interval_s: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Storage {
    Disk,
    Memory,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Buffer {
    pub seconds: u32,
    pub storage: Storage,
    pub keep_after_game_s: u32,
}

impl Default for Buffer {
    fn default() -> Self {
        Buffer {
            seconds: 120,
            storage: Storage::Memory,
            keep_after_game_s: 30,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    #[serde(flatten)]
    pub output: OutputAudio,
    #[serde(
        deserialize_with = "extra_apps::deserialize",
        serialize_with = "extra_apps::serialize"
    )]
    pub extra_apps: Vec<String>,
    pub microphone: bool,
    pub microphone_device: String,
    pub microphone_volume: f32,
    pub separate_tracks: bool,
    pub bitrate_kbps: u32,
}

pub const AUDIO_BITRATES: [u32; 4] = [96, 128, 160, 192];

impl Default for Audio {
    fn default() -> Self {
        Audio {
            output: OutputAudio::default(),
            extra_apps: Vec::new(),
            microphone: true,
            microphone_device: String::new(),
            microphone_volume: 1.0,
            separate_tracks: true,
            bitrate_kbps: 160,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputAudio {
    pub system: bool,
    pub game_only: bool,
}

impl Default for OutputAudio {
    fn default() -> Self {
        OutputAudio {
            system: true,
            game_only: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub enabled: bool,
    pub microphone_device: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub save_clip: String,
    pub toggle_recording: String,
    pub open_library: String,
    pub gamepad_save: bool,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Hotkeys {
            save_clip: "Alt+F10".into(),
            toggle_recording: "Alt+F9".into(),
            open_library: "Alt+F11".into(),
            gamepad_save: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detection {
    pub enabled: bool,
    pub always: Vec<String>,
    pub never: Vec<String>,
    #[serde(flatten)]
    pub lists: DetectionLists,
}

impl Default for Detection {
    fn default() -> Self {
        Detection {
            enabled: true,
            always: Vec::new(),
            never: Vec::new(),
            lists: DetectionLists::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DetectionLists {
    pub use_launcher_libraries: bool,
    pub use_game_bar_list: bool,
    pub use_discord_list: bool,
}

impl Default for DetectionLists {
    fn default() -> Self {
        DetectionLists {
            use_launcher_libraries: true,
            use_game_bar_list: true,
            use_discord_list: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub clips_folder: String,
    pub watch_folders: Vec<String>,
}

impl Library {
    #[must_use]
    pub fn clips_dir(&self) -> PathBuf {
        match self.clips_folder.trim() {
            "" => crate::paths::default_clips_dir(),
            dir => PathBuf::from(dir),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editor {
    pub ffmpeg: String,
    pub export_device: EncodeDevice,
    pub fade_in_s: f64,
    pub fade_out_s: f64,
    pub snap_to_quiet: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Editor {
            ffmpeg: String::new(),
            export_device: EncodeDevice::Auto,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
            snap_to_quiet: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invalid {
    pub field: String,
    pub message: String,
}

fn bad(field: &str, message: impl Into<String>) -> Invalid {
    Invalid {
        field: field.into(),
        message: message.into(),
    }
}

pub const FPS_CHOICES: [u32; 5] = [30, 60, 120, 144, 165];

impl Settings {
    #[must_use]
    pub fn validate(&self) -> Vec<Invalid> {
        let mut out = Vec::new();
        if let Err(error) = normalize_extra_apps(&self.audio.extra_apps) {
            out.push(bad("audio.extra_apps", error));
        }
        if !FPS_CHOICES.contains(&self.capture.fps) {
            out.push(bad(
                "capture.fps",
                "Pick 30, 60, 120, 144 or 165 frames per second.",
            ));
        }
        if !(1..=10).contains(&self.encoder.keyframe_interval_s) {
            out.push(bad(
                "encoder.keyframe_interval_s",
                "Keyframes can be 1 to 10 seconds apart.",
            ));
        }
        if !(10..=1800).contains(&self.buffer.seconds) {
            out.push(bad(
                "buffer.seconds",
                "The replay can be 10 seconds to 30 minutes long.",
            ));
        }
        if self.buffer.keep_after_game_s > 600 {
            out.push(bad(
                "buffer.keep_after_game_s",
                "Keep it for 10 minutes at most after a game closes.",
            ));
        }
        if !AUDIO_BITRATES.contains(&self.audio.bitrate_kbps) {
            out.push(bad(
                "audio.bitrate_kbps",
                "Audio bitrate can be 96, 128, 160 or 192 kbps.",
            ));
        }
        if !(0.0..=4.0).contains(&self.audio.microphone_volume) {
            out.push(bad(
                "audio.microphone_volume",
                "Microphone volume goes from 0 to 400 %.",
            ));
        }
        let folder = self.library.clips_folder.trim();
        if !folder.is_empty() && !Path::new(folder).is_absolute() {
            out.push(bad(
                "library.clips_folder",
                "Use a full path, like D:\\Clips.",
            ));
        }
        for (index, folder) in self.library.watch_folders.iter().enumerate() {
            if !Path::new(folder.trim()).is_absolute() {
                out.push(bad(
                    &format!("library.watch_folders.{index}"),
                    "Use a full path.",
                ));
            }
        }
        let keys = [
            ("hotkeys.save_clip", &self.hotkeys.save_clip),
            ("hotkeys.toggle_recording", &self.hotkeys.toggle_recording),
            ("hotkeys.open_library", &self.hotkeys.open_library),
        ];
        for (field, key) in keys {
            if !key.trim().is_empty()
                && let Err(error) = parse_hotkey(key)
            {
                out.push(bad(field, error));
            }
        }
        for (index, (field, key)) in keys.iter().enumerate() {
            let taken = keys[..index].iter().any(|(_, existing)| {
                !existing.trim().is_empty() && parse_hotkey(existing).ok() == parse_hotkey(key).ok()
            });
            if taken && !key.trim().is_empty() && parse_hotkey(key).is_ok() {
                out.push(bad(
                    field,
                    "Another Backtrack shortcut already uses this key.",
                ));
            }
        }
        let fades = [
            ("editor.fade_in_s", self.editor.fade_in_s),
            ("editor.fade_out_s", self.editor.fade_out_s),
        ];
        for (field, seconds) in fades {
            if !(0.0..=5.0).contains(&seconds) {
                out.push(bad(field, "Fades can be 0 to 5 seconds."));
            }
        }
        out
    }

    pub fn load(path: &Path) -> Result<Settings, String> {
        Settings::load_checked(path).map(|loaded| loaded.settings)
    }

    pub fn load_checked(path: &Path) -> Result<Loaded, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Settings::parse(&text)
                .map_err(|error| format!("{} has a mistake: {error}", path.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Loaded::default()),
            Err(error) => Err(format!("Couldn't read {}: {error}", path.display())),
        }
    }

    pub fn parse(text: &str) -> Result<Loaded, serde_json::Error> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: serde_json::Value = serde_json::from_str(text)?;
        let whole = Settings::deserialize(&value);
        let user = match (whole, value.as_object()) {
            (Ok(settings), _) => {
                return Ok(Loaded {
                    settings,
                    reset: Vec::new(),
                });
            }
            (Err(error), None) => return Err(error),
            (Err(_), Some(user)) => user,
        };
        let mut kept = serde_json::to_value(Settings::default())?;
        let mut reset = Vec::new();
        keep_good(&mut kept, &mut Vec::new(), user, &mut reset);
        Ok(Loaded {
            settings: Settings::deserialize(&kept)?,
            reset,
        })
    }
}
