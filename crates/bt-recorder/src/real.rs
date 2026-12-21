use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bt_audio::{AudioOptions, AudioSession, AudioStats};
use bt_buffer::{ReplayBuffer, Stats, Store};
use bt_core::clock::Hns;
use bt_core::game::{Candidate, DetectEvent, Game};
use bt_core::media::{MediaEvent, Packet, PacketSource, Track};
use bt_detect::Detector;
use bt_library::{Library, NewClip};
use bt_mux::{MuxOptions, MuxReport};
use bt_video::{VideoOptions, VideoSession, VideoStats};
use crossbeam_channel::Sender;

use crate::backend::{
    AudioBackend, Backends, Buffer, BufferBackend, Clips, Clock, Detect, DetectBackend, LiveAudio,
    LiveVideo, Saver, VideoBackend,
};
use crate::platform::SystemPlatform;

impl Backends {
    #[must_use]
    pub fn real(library_db: PathBuf) -> Backends {
        Backends {
            detect: Box::new(RealDetect),
            video: Box::new(RealVideo),
            audio: Box::new(RealAudio),
            buffer: Box::new(RealBuffer),
            saver: Arc::new(Mp4Saver),
            clips: Arc::new(LibraryClips { db: library_db }),
            platform: Box::new(SystemPlatform),
            clock: Box::new(SystemClock),
        }
    }
}

struct RealDetect;

impl DetectBackend for RealDetect {
    fn open(&self, config: bt_detect::Config) -> Box<dyn Detect> {
        Box::new(Detector::new(config))
    }
}

impl Detect for Detector {
    fn set_config(&mut self, config: bt_detect::Config) {
        Detector::set_config(self, config);
    }

    fn tick(&mut self, now: Duration) -> Vec<DetectEvent> {
        Detector::tick(self, now)
    }

    fn next_tick_in(&self) -> Duration {
        Detector::next_tick_in(self)
    }

    fn current(&self) -> Vec<Game> {
        Detector::current(self)
    }

    fn candidates(&self) -> Vec<Candidate> {
        Detector::candidates(self)
    }
}

struct RealVideo;

impl VideoBackend for RealVideo {
    fn start(
        &self,
        options: VideoOptions,
        zero: Hns,
        track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<Box<dyn LiveVideo>, String> {
        Ok(Box::new(VideoSession::start(
            options, zero, track_id, sink,
        )?))
    }
}

impl LiveVideo for VideoSession {
    fn stats(&self) -> VideoStats {
        VideoSession::stats(self)
    }

    fn request_keyframe(&self) {
        VideoSession::request_keyframe(self);
    }

    fn stop(self: Box<Self>) {
        VideoSession::stop(*self);
    }
}

struct RealAudio;

impl AudioBackend for RealAudio {
    fn start(
        &self,
        options: AudioOptions,
        zero: Hns,
        first_track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<Box<dyn LiveAudio>, String> {
        Ok(Box::new(AudioSession::start(
            &options,
            zero,
            first_track_id,
            sink,
        )?))
    }
}

impl LiveAudio for AudioSession {
    fn stats(&self) -> AudioStats {
        AudioSession::stats(self)
    }

    fn set_microphone_volume(&self, volume: f32) {
        AudioSession::set_microphone_volume(self, volume);
    }

    fn stop(self: Box<Self>) {
        AudioSession::stop(*self);
    }
}

struct RealBuffer;

impl BufferBackend for RealBuffer {
    fn open(&self, store: Store, keep: Hns) -> std::io::Result<Box<dyn Buffer>> {
        Ok(Box::new(ReplayBuffer::new(store, keep)?))
    }
}

impl Buffer for ReplayBuffer {
    fn set_track(&self, track: Track) {
        ReplayBuffer::set_track(self, track);
    }

    fn push(&self, packet: Packet) -> std::io::Result<()> {
        ReplayBuffer::push(self, packet)
    }

    fn snapshot(&self, seconds: f64) -> std::io::Result<Box<dyn PacketSource>> {
        ReplayBuffer::snapshot(self, seconds)
    }

    fn stats(&self) -> Stats {
        ReplayBuffer::stats(self)
    }

    fn clear(&self) {
        ReplayBuffer::clear(self);
    }

    fn trim_front(&self, seconds: f64, max_bytes: u64) {
        ReplayBuffer::trim_front(self, seconds, max_bytes);
    }

    fn shared_packets(&self) -> Option<Vec<Packet>> {
        ReplayBuffer::shared_packets(self)
    }
}

struct Mp4Saver;

impl Saver for Mp4Saver {
    fn write(
        &self,
        source: &mut dyn PacketSource,
        out: &Path,
        title: &str,
    ) -> std::io::Result<MuxReport> {
        let options = MuxOptions {
            title: Some(title.to_string()),
            ..MuxOptions::default()
        };
        bt_mux::write_mp4(source, out, &options)
    }
}

struct LibraryClips {
    db: PathBuf,
}

impl Clips for LibraryClips {
    fn path_for(&self, clips_dir: &Path, game: Option<&str>, created: i64) -> PathBuf {
        bt_library::clip_path(clips_dir, game, created)
    }

    fn add(&self, clip: NewClip) -> Result<i64, String> {
        let library =
            Library::open(&self.db).map_err(|err| format!("Couldn't open the library: {err}"))?;
        library
            .add(&clip)
            .map_err(|err| format!("Couldn't add the clip to the library: {err}"))
    }
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Hns {
        bt_core::clock::now()
    }

    fn wall(&self) -> i64 {
        bt_core::time::now_unix()
    }
}
