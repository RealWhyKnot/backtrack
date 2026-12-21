use std::path::{Path, PathBuf};
use std::time::Duration;

use bt_audio::{AudioOptions, AudioStats};
use bt_buffer::{Stats, Store};
use bt_core::clock::Hns;
use bt_core::game::{Candidate, DetectEvent, Game};
use bt_core::media::{MediaEvent, Packet, PacketSource, Track};
use bt_library::NewClip;
use bt_mux::MuxReport;
use bt_video::{VideoOptions, VideoStats};
use crossbeam_channel::Sender;

pub trait Detect {
    fn set_config(&mut self, config: bt_detect::Config);
    fn tick(&mut self, now: Duration) -> Vec<DetectEvent>;
    fn next_tick_in(&self) -> Duration;
    fn current(&self) -> Vec<Game>;
    fn candidates(&self) -> Vec<Candidate>;
}

pub trait DetectBackend: Send {
    fn open(&self, config: bt_detect::Config) -> Box<dyn Detect>;
}

pub trait VideoBackend: Send {
    fn start(
        &self,
        options: VideoOptions,
        zero: Hns,
        track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<Box<dyn LiveVideo>, String>;
}

pub trait LiveVideo {
    fn stats(&self) -> VideoStats;
    fn request_keyframe(&self);
    fn stop(self: Box<Self>);
}

pub trait AudioBackend: Send {
    fn start(
        &self,
        options: AudioOptions,
        zero: Hns,
        first_track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<Box<dyn LiveAudio>, String>;
}

pub trait LiveAudio {
    fn stats(&self) -> AudioStats;
    fn set_microphone_volume(&self, volume: f32);
    fn stop(self: Box<Self>);
}

pub trait Buffer {
    fn set_track(&self, track: Track);
    fn push(&self, packet: Packet) -> std::io::Result<()>;
    fn snapshot(&self, seconds: f64) -> std::io::Result<Box<dyn PacketSource>>;
    fn stats(&self) -> Stats;
    fn clear(&self);
    fn trim_front(&self, seconds: f64, max_bytes: u64);
    fn shared_packets(&self) -> Option<Vec<Packet>>;
}

pub trait BufferBackend: Send {
    fn open(&self, store: Store, keep: Hns) -> std::io::Result<Box<dyn Buffer>>;
}

pub trait Saver: Send + Sync {
    fn write(
        &self,
        source: &mut dyn PacketSource,
        out: &Path,
        title: &str,
    ) -> std::io::Result<MuxReport>;
}

pub trait Clips: Send + Sync {
    fn path_for(&self, clips_dir: &Path, game: Option<&str>, created: i64) -> PathBuf;
    fn add(&self, clip: NewClip) -> Result<i64, String>;
}

pub trait Platform: Send {
    fn idle_profile(&self);
    fn recording_profile(&self);
    fn trim_memory(&self);
    fn monitor_of_window(&self, window: isize) -> Option<isize>;
    fn window_open(&self, window: isize) -> bool;
    fn window_minimized(&self, window: isize) -> bool;
    fn restore_behind(&self, window: isize) -> bool;
    fn watch_exit(&self, pid: u32, exited: Sender<u32>) -> Option<Box<dyn Send>>;
}

pub trait Clock: Send {
    fn now(&self) -> Hns;
    fn wall(&self) -> i64;
}

pub struct Backends {
    pub detect: Box<dyn DetectBackend>,
    pub video: Box<dyn VideoBackend>,
    pub audio: Box<dyn AudioBackend>,
    pub buffer: Box<dyn BufferBackend>,
    pub saver: std::sync::Arc<dyn Saver>,
    pub clips: std::sync::Arc<dyn Clips>,
    pub platform: Box<dyn Platform>,
    pub clock: Box<dyn Clock>,
}
