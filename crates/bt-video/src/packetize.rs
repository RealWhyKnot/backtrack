use std::sync::Arc;

use bt_core::media::{MediaEvent, Packet, StreamKind, Track, TrackRole, VideoCodec, VideoConfig};
use crossbeam_channel::{Sender, TrySendError};

use crate::annexb::{self, contains_idr, is_annexb};
use crate::codec_config::codec_private;
use crate::pacing::{Pacer, TIMESCALE};

pub(crate) struct EncodedFrame<'buf> {
    pub data: &'buf [u8],
    pub sample_time: i64,
    pub clean_point: bool,
    pub sequence_header: Option<&'buf [u8]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PacketCounts {
    pub sent: u64,
    pub keyframes: u64,
    pub waiting_for_config: u64,
    pub dropped: u64,
}

pub(crate) struct Packetizer {
    codec: VideoCodec,
    track_id: u32,
    width: u32,
    height: u32,
    pacer: Pacer,
    sink: Sender<MediaEvent>,
    config: Option<VideoConfig>,
    scratch: Vec<u8>,
    last_tick: Option<u64>,
    burst: u64,
    resync: bool,
    pub counts: PacketCounts,
}

impl Packetizer {
    pub(crate) fn new(
        codec: VideoCodec,
        track_id: u32,
        width: u32,
        height: u32,
        pacer: Pacer,
        sink: Sender<MediaEvent>,
    ) -> Packetizer {
        Packetizer {
            codec,
            track_id,
            width,
            height,
            pacer,
            sink,
            config: None,
            scratch: Vec::new(),
            last_tick: None,
            burst: 0,
            resync: false,
            counts: PacketCounts::default(),
        }
    }

    pub(crate) fn push(&mut self, frame: &EncodedFrame<'_>) -> bool {
        if frame.data.is_empty() {
            return true;
        }
        let annexb_input = self.codec != VideoCodec::Av1 && is_annexb(frame.data);
        let keyframe = if annexb_input {
            frame.clean_point || contains_idr(self.codec, frame.data)
        } else {
            frame.clean_point
        };
        if keyframe {
            let private = codec_private(self.codec, frame.data).or_else(|| {
                frame
                    .sequence_header
                    .and_then(|header| codec_private(self.codec, header))
            });
            if let Some(private) = private {
                match self.announce(private) {
                    Delivery::Sent => {}
                    Delivery::Dropped => {
                        if self.config.is_none() {
                            self.counts.waiting_for_config += 1;
                        }
                        return true;
                    }
                    Delivery::Closed => return false,
                }
            }
        }
        if self.config.is_none() {
            self.counts.waiting_for_config += 1;
            return true;
        }
        if self.resync && !keyframe {
            self.note_drop();
            return true;
        }
        if annexb_input {
            annexb::to_length_prefixed(self.codec, frame.data, &mut self.scratch);
        } else if self.codec == VideoCodec::Av1 {
            annexb::strip_temporal_delimiters(frame.data, &mut self.scratch);
        } else {
            self.scratch.clear();
            self.scratch.extend_from_slice(frame.data);
        }
        let mut tick = self.pacer.tick_from_sample_time(frame.sample_time);
        if let Some(last) = self.last_tick
            && tick <= last
        {
            tick = last + 1;
        }
        self.last_tick = Some(tick);
        let pts = self.pacer.pts(tick);
        let packet = Packet {
            track: self.track_id,
            pts,
            dts: pts,
            duration: self.pacer.duration(tick),
            keyframe,
            data: Arc::from(self.scratch.as_slice()),
        };
        match self.deliver(MediaEvent::Packet(packet)) {
            Delivery::Sent => {
                self.counts.sent += 1;
                if keyframe {
                    self.counts.keyframes += 1;
                }
                true
            }
            Delivery::Dropped => true,
            Delivery::Closed => false,
        }
    }

    fn deliver(&mut self, event: MediaEvent) -> Delivery {
        match self.sink.try_send(event) {
            Ok(()) => {
                if self.burst > 0 {
                    tracing::info!(
                        "video queue caught up after dropping {} packets",
                        self.burst
                    );
                    self.burst = 0;
                }
                self.resync = false;
                Delivery::Sent
            }
            Err(TrySendError::Full(_)) => {
                self.note_drop();
                Delivery::Dropped
            }
            Err(TrySendError::Disconnected(_)) => Delivery::Closed,
        }
    }

    fn note_drop(&mut self) {
        if self.burst == 0 {
            tracing::warn!("video queue is full; dropping packets until the next keyframe fits");
        }
        self.burst += 1;
        self.counts.dropped += 1;
        self.resync = true;
    }

    fn announce(&mut self, codec_private: Vec<u8>) -> Delivery {
        if self
            .config
            .as_ref()
            .is_some_and(|config| config.codec_private == codec_private)
        {
            return Delivery::Sent;
        }
        let config = VideoConfig {
            codec: self.codec,
            width: self.width,
            height: self.height,
            fps_num: self.pacer.fps(),
            fps_den: 1,
            timescale: TIMESCALE,
            codec_private,
        };
        let track = MediaEvent::Track(Track {
            id: self.track_id,
            role: TrackRole::Video,
            kind: StreamKind::Video(config.clone()),
        });
        let delivery = self.deliver(track);
        if delivery == Delivery::Sent {
            self.config = Some(config);
        }
        delivery
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Delivery {
    Sent,
    Dropped,
    Closed,
}
