use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::game::{Candidate, Game};
use crate::perf::RecorderPerf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    SaveClip { seconds: Option<u32> },
    Pause,
    Resume,
    ReloadSettings,
    OpenLibrary,
    OpenEditor { path: String },
    OpenSettings,
    ListCandidates,
    Quit,
    CheckForUpdates,
    ApplyUpdate,
    SkipUpdate { version: String },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    #[default]
    Library,
    Editor,
    Settings,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecorderState {
    #[default]
    Idle,
    Starting,
    Recording,
    Paused,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub state: RecorderState,
    pub game: Option<Game>,
    pub buffered_seconds: f64,
    pub buffer_bytes: u64,
    pub encoder: Option<String>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub dropped_frames: u64,
    pub problems: Vec<Problem>,
    #[serde(default)]
    pub update: Box<UpdateStatus>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading,
    Ready,
    Unreachable,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateStatus {
    pub state: UpdateState,
    pub current: String,
    pub can_update: bool,
    pub version: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub key: String,
    pub text: String,
    pub urgent: bool,
}

impl Problem {
    pub fn new(key: impl Into<String>, text: impl Into<String>) -> Problem {
        Problem {
            key: key.into(),
            text: text.into(),
            urgent: false,
        }
    }

    pub fn urgent(key: impl Into<String>, text: impl Into<String>) -> Problem {
        Problem {
            key: key.into(),
            text: text.into(),
            urgent: true,
        }
    }

    #[must_use]
    pub fn is(&self, key: ProblemKey) -> bool {
        self.key == key.as_str()
    }

    #[must_use]
    pub fn is_hotkey(&self) -> bool {
        self.key.starts_with(HOTKEY_PREFIX)
    }
}

const HOTKEY_PREFIX: &str = "hotkey.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKey {
    Recording,
    Audio,
    Encoder,
    Settings,
    DetectionOff,
    CaptureOff,
    Recorder,
    Pipe,
    Autostart,
    ClipsFolder,
    Voice,
    Minimized,
}

impl ProblemKey {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ProblemKey::Recording => "recording",
            ProblemKey::Audio => "audio",
            ProblemKey::Encoder => "encoder",
            ProblemKey::Settings => "settings",
            ProblemKey::DetectionOff => "detection_off",
            ProblemKey::CaptureOff => "capture_off",
            ProblemKey::Recorder => "recorder",
            ProblemKey::Pipe => "pipe",
            ProblemKey::Autostart => "autostart",
            ProblemKey::ClipsFolder => "clips_folder",
            ProblemKey::Voice => "voice",
            ProblemKey::Minimized => "minimized",
        }
    }

    #[must_use]
    pub fn hotkey(action: &str) -> String {
        format!("{HOTKEY_PREFIX}{action}")
    }
}

impl From<ProblemKey> for String {
    fn from(key: ProblemKey) -> String {
        key.as_str().to_string()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Status {
        status: Status,
    },
    ClipSaved {
        path: String,
        game: Option<String>,
        seconds: f64,
    },
    ClipFailed {
        error: String,
    },
    WindowMinimized {
        game: String,
        restore_in: Option<u32>,
    },
    WindowRestored {
        game: String,
    },
    LibraryChanged,
    Open {
        page: Page,
        path: Option<String>,
    },
    Candidates {
        candidates: Vec<Candidate>,
    },
    ExportProgress {
        job: u64,
        fraction: f64,
    },
    ExportDone {
        job: u64,
        path: String,
    },
    ExportFailed {
        job: u64,
        error: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cpu_retry: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        details: Option<String>,
    },
    Perf {
        perf: Box<RecorderPerf>,
    },
    VoiceHeard {
        text: String,
        saved: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    WatchPerf,
}

#[must_use]
pub fn legacy_pipe_head(user: &str, session: &str) -> String {
    let clean: String = format!("{user}-{session}")
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    format!(r"\\.\pipe\{}-{}", crate::APP_ID, clean)
}

#[must_use]
pub fn data_tag(data: &Path) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in folder_key(data).bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:012x}", hash & 0xffff_ffff_ffff)
}

#[must_use]
pub fn folder_key(data: &Path) -> String {
    let full = std::fs::canonicalize(data)
        .or_else(|_| std::path::absolute(data))
        .unwrap_or_else(|_| data.to_path_buf());
    normalize(&full.to_string_lossy())
}

fn normalize(path: &str) -> String {
    let text = path.replace('/', r"\");
    let text = match text.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    };
    text.trim_end_matches('\\').to_lowercase()
}
