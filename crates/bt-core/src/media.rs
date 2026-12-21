use std::sync::Arc;

use bt_num::saturate;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    Aac,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackRole {
    Video,
    Mix,
    Game,
    System,
    Microphone,
    ExtraApps,
}

impl TrackRole {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            TrackRole::Video => "Video",
            TrackRole::Mix => "Mix",
            TrackRole::Game => "Game",
            TrackRole::System => "System",
            TrackRole::Microphone => "Microphone",
            TrackRole::ExtraApps => "Other apps",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoConfig {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub timescale: u32,
    pub codec_private: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioConfig {
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate: u32,
    pub timescale: u32,
    pub codec_private: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamKind {
    Video(VideoConfig),
    Audio(AudioConfig),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: u32,
    pub role: TrackRole,
    pub kind: StreamKind,
}

impl Track {
    #[must_use]
    pub fn timescale(&self) -> u32 {
        match &self.kind {
            StreamKind::Video(video) => video.timescale,
            StreamKind::Audio(audio) => audio.timescale,
        }
    }

    #[must_use]
    pub fn is_video(&self) -> bool {
        matches!(self.kind, StreamKind::Video(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub track: u32,
    pub pts: i64,
    pub dts: i64,
    pub duration: u32,
    pub keyframe: bool,
    pub data: Arc<[u8]>,
}

#[derive(Clone, Debug)]
pub enum MediaEvent {
    Track(Track),
    Packet(Packet),
    Ended { track: u32, error: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketInfo {
    pub track: u32,
    pub pts: i64,
    pub dts: i64,
    pub duration: u32,
    pub keyframe: bool,
    pub size: u32,
}

impl From<&Packet> for PacketInfo {
    fn from(packet: &Packet) -> PacketInfo {
        PacketInfo {
            track: packet.track,
            pts: packet.pts,
            dts: packet.dts,
            duration: packet.duration,
            keyframe: packet.keyframe,
            size: saturate::<u32, _>(packet.data.len()),
        }
    }
}

pub trait PacketSource: Send {
    fn tracks(&self) -> &[Track];
    fn packets(&self) -> &[PacketInfo];
    fn read(&mut self, index: usize, out: &mut Vec<u8>) -> std::io::Result<()>;
}

#[derive(Clone, Debug, Default)]
pub struct Recording {
    pub tracks: Vec<Track>,
    pub infos: Vec<PacketInfo>,
    pub data: Vec<Arc<[u8]>>,
}

impl Recording {
    pub fn push(&mut self, packet: Packet) {
        self.infos.push(PacketInfo::from(&packet));
        self.data.push(packet.data);
    }
}

impl PacketSource for Recording {
    fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    fn packets(&self) -> &[PacketInfo] {
        &self.infos
    }

    fn read(&mut self, index: usize, out: &mut Vec<u8>) -> std::io::Result<()> {
        let data = self
            .data
            .get(index)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no such packet"))?;
        out.clear();
        out.extend_from_slice(data);
        Ok(())
    }
}
