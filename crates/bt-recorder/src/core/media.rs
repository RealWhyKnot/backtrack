use bt_core::clock::Hns;
use bt_core::media::{MediaEvent, Packet, Track};
use crossbeam_channel::Receiver;

use super::{Core, Held, MIN_PREVIOUS, clash};
use crate::backend::Buffer;
use crate::plan::{FIRST_AUDIO_TRACK, VIDEO_TRACK};
use crate::problems;

impl Core {
    pub(crate) fn video_event(&mut self, event: Option<MediaEvent>) {
        let now = self.now();
        let event = event.unwrap_or_else(|| MediaEvent::Ended {
            track: VIDEO_TRACK,
            error: Some(problems::CAPTURE_ENDED.into()),
        });
        match event {
            MediaEvent::Track(track) => {
                self.take_track(track);
                self.publish(now);
            }
            MediaEvent::Packet(packet) => self.packet(packet, now),
            MediaEvent::Ended { error, .. } => self.video_ended(error, now),
        }
    }

    pub(crate) fn audio_event(&mut self, event: Option<MediaEvent>) {
        let now = self.now();
        let event = event.unwrap_or(MediaEvent::Ended {
            track: FIRST_AUDIO_TRACK,
            error: None,
        });
        match event {
            MediaEvent::Track(track) => self.take_track(track),
            MediaEvent::Packet(packet) => self.packet(packet, now),
            MediaEvent::Ended { error, .. } => self.audio_ended(error.as_ref(), now),
        }
    }

    fn take_track(&mut self, track: Track) {
        if self
            .held
            .as_ref()
            .is_some_and(|held| held.clashes(&track) && held.has_footage())
        {
            tracing::info!(
                "track {} changed, keeping the footage from before it apart",
                track.id
            );
            let keyframe = !track.is_video();
            self.set_aside(|held_track| !clash(held_track, &track), keyframe);
        }
        if !track.is_video()
            && let Some(layout) = self.audio_layout.as_mut()
        {
            layout.push(track.id);
        }
        let Some(held) = self.held.as_mut() else {
            return;
        };
        if track.is_video() {
            held.video_scale = track.timescale();
        }
        held.tracks.retain(|existing| {
            existing.id != track.id && !(existing.is_video() && track.is_video())
        });
        held.tracks.push(track.clone());
        held.buffer.set_track(track);
    }

    fn packet(&mut self, packet: Packet, now: Hns) {
        match self.take_packet(packet) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::InvalidInput => {
                self.packet_rejected(&err);
            }
            Err(err) => self.buffer_write_failed(&err.to_string(), now),
        }
    }

    fn packet_rejected(&mut self, error: &std::io::Error) {
        let Some(held) = self.held.as_mut() else {
            return;
        };
        held.rejected += 1;
        if held.rejected == 1 {
            tracing::warn!("the replay buffer turned a packet down, dropping it: {error}");
        } else {
            tracing::debug!(
                "the replay buffer turned packet {} down: {error}",
                held.rejected
            );
        }
    }

    fn take_packet(&mut self, packet: Packet) -> std::io::Result<()> {
        if packet.track != VIDEO_TRACK && self.audio_layout.is_some() {
            self.settle_audio_layout();
        }
        let Some(held) = self.held.as_mut() else {
            return Ok(());
        };
        let end = (packet.track == VIDEO_TRACK && held.video_scale > 0).then(|| {
            Hns::from_timescale(packet.pts + i64::from(packet.duration), held.video_scale)
        });
        held.buffer.push(packet)?;
        held.end = held.end.max(end);
        Ok(())
    }

    pub(super) fn drain(&mut self, events: &Receiver<MediaEvent>) {
        for event in events.try_iter() {
            match event {
                MediaEvent::Track(track) => self.take_track(track),
                MediaEvent::Packet(packet) => {
                    if let Err(err) = self.take_packet(packet) {
                        tracing::debug!("dropped a packet while draining: {err}");
                    }
                }
                MediaEvent::Ended { .. } => {}
            }
        }
    }

    pub(super) fn settle_audio_layout(&mut self) {
        let Some(layout) = self.audio_layout.take() else {
            return;
        };
        let kept = |track: &Track| track.is_video() || layout.contains(&track.id);
        let Some(held) = self.held.as_mut() else {
            return;
        };
        if held.tracks.iter().all(kept) {
            return;
        }
        if held.has_footage() {
            tracing::info!("the audio tracks changed, keeping the footage from before apart");
            self.set_aside(kept, true);
        } else {
            held.tracks.retain(kept);
        }
    }

    fn set_aside(&mut self, kept: impl Fn(&Track) -> bool, keyframe: bool) {
        let Some(held) = self.held.as_ref() else {
            return;
        };
        let buffer = match self.backends.buffer.open(held.store.clone(), held.keep) {
            Ok(buffer) => buffer,
            Err(err) => {
                tracing::warn!("couldn't keep the footage from before the change: {err}");
                return;
            }
        };
        let tracks: Vec<Track> = held
            .tracks
            .iter()
            .filter(|track| kept(track))
            .cloned()
            .collect();
        for track in &tracks {
            buffer.set_track(track.clone());
        }
        let fresh = Held {
            game: held.game.clone(),
            video_scale: held.video_scale,
            end: held.end,
            tracks,
            ..Held::new(buffer, held.store.clone(), held.keep)
        };
        if let Some(old) = self.held.replace(fresh) {
            self.set_previous(old);
        }
        if keyframe && let Some(session) = &self.session {
            session.video.request_keyframe();
        }
    }

    pub(super) fn set_previous(&mut self, mut held: Held) {
        let seconds = held.buffer.stats().seconds;
        if seconds < MIN_PREVIOUS {
            tracing::info!(
                "letting {seconds:.1} s of footage from before the change go, it's too short to keep"
            );
            self.retire(held.buffer);
            return;
        }
        self.drop_previous();
        held.parked = Some(self.now());
        self.previous = Some(held);
    }

    pub(super) fn retire(&mut self, buffer: Box<dyn Buffer>) {
        buffer.clear();
        if self.saves.busy() {
            self.retired.push(buffer);
        }
    }

    pub(super) fn drop_previous(&mut self) {
        if let Some(previous) = self.previous.take() {
            self.retire(previous.buffer);
        }
    }

    pub(super) fn trim_previous(&mut self, now: Hns) {
        let Some(previous) = self.previous.as_ref() else {
            return;
        };
        let window = f64::from(self.config.settings.buffer.seconds);
        let age = previous
            .parked
            .map_or(0.0, |parked| Hns(now.0 - parked.0).as_secs_f64().max(0.0));
        let (held_seconds, held_bytes, cap) = match self.held.as_ref() {
            Some(held) => {
                let stats = held.buffer.stats();
                (stats.seconds, stats.bytes_used, held.store.max_bytes())
            }
            None => (0.0, 0, previous.store.max_bytes()),
        };
        let seconds = (window - held_seconds).min(window - age);
        if seconds > MIN_PREVIOUS {
            previous
                .buffer
                .trim_front(seconds, cap.saturating_sub(held_bytes));
            if previous.buffer.stats().seconds >= MIN_PREVIOUS {
                return;
            }
        }
        tracing::info!("released the footage from before the last change");
        self.drop_previous();
    }
}
