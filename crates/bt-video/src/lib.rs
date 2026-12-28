mod annexb;
mod bitstream;
mod choice;
mod codec_config;
mod hdr;
mod letterbox;
mod pacing;
mod packetize;
#[cfg(windows)]
mod win;

pub use choice::codec_label;

use bt_core::clock::Hns;
use bt_core::media::{MediaEvent, VideoCodec};
use bt_core::settings::{CodecChoice, EncodeDevice, Quality, Resolution};
use crossbeam_channel::Sender;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Window(isize),
    Monitor(isize),
    PrimaryMonitor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoOptions {
    pub target: Target,
    pub fps: u32,
    pub resolution: Resolution,
    pub codec: CodecChoice,
    pub device: EncodeDevice,
    pub adapter: String,
    pub quality: Quality,
    pub keyframe_interval_s: u32,
    pub capture_cursor: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct EncoderInfo {
    pub codec: VideoCodec,
    pub name: String,
    pub hardware: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Adapter {
    pub luid: String,
    pub name: String,
    pub vendor_id: u32,
    pub dedicated_vram: u64,
    pub integrated: bool,
    pub encoders: Vec<EncoderInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct VideoStats {
    pub encoder: String,
    pub hardware: bool,
    pub codec: Option<VideoCodec>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
    pub frames: u64,
    pub repeated: u64,
    pub dropped: u64,
}

pub struct VideoSession {
    #[cfg(windows)]
    inner: win::Session,
    #[cfg(not(windows))]
    _private: (),
}

#[cfg(not(windows))]
const UNSUPPORTED: &str = "Screen capture isn't available on this system.";

impl VideoSession {
    pub fn start(
        options: VideoOptions,
        zero: Hns,
        track_id: u32,
        sink: Sender<MediaEvent>,
    ) -> Result<VideoSession, String> {
        #[cfg(windows)]
        {
            win::Session::start(options, zero, track_id, sink).map(|inner| VideoSession { inner })
        }
        #[cfg(not(windows))]
        {
            let _ = (options, zero, track_id, sink);
            Err(UNSUPPORTED.to_string())
        }
    }

    #[must_use]
    pub fn stats(&self) -> VideoStats {
        #[cfg(windows)]
        {
            self.inner.stats()
        }
        #[cfg(not(windows))]
        {
            VideoStats::default()
        }
    }

    pub fn request_keyframe(&self) {
        #[cfg(windows)]
        self.inner.request_keyframe();
    }

    pub fn stop(self) {
        #[cfg(windows)]
        self.inner.stop();
    }
}

#[must_use]
pub fn adapters() -> Vec<Adapter> {
    #[cfg(windows)]
    {
        win::adapters()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[must_use]
pub fn capture_supported() -> bool {
    #[cfg(windows)]
    {
        win::capture_supported()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub struct VideoMemory {
    #[cfg(windows)]
    inner: win::MemoryWatch,
}

impl VideoMemory {
    #[must_use]
    pub fn open() -> VideoMemory {
        VideoMemory {
            #[cfg(windows)]
            inner: win::MemoryWatch::new(),
        }
    }

    #[must_use]
    pub fn read(&self) -> Vec<bt_core::perf::AdapterMemory> {
        #[cfg(windows)]
        {
            self.inner.read()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }
}
