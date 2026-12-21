use std::time::Duration;

use bt_buffer::Store;
use bt_core::clock::Hns;
use bt_core::game::Game;
use bt_core::media::Packet;

use super::{Core, Held, after};
use crate::backend::Buffer;

impl Core {
    pub(super) fn resume_point(&self, game: Option<&Game>) -> Option<Hns> {
        let held = self.held.as_ref()?;
        let same = match (held.game.as_ref(), game) {
            (Some(held_game), Some(next_game)) => {
                held_game.pid == next_game.pid && held_game.exe == next_game.exe
            }
            (None, None) => true,
            _ => false,
        };
        held.end.filter(|_| same)
    }

    pub(super) fn ensure_buffer(
        &mut self,
        store: Store,
        keep: Hns,
        resume: bool,
    ) -> std::io::Result<()> {
        if !resume {
            self.settled_saves(Hns(i64::MAX));
            let footage = self.held.as_ref().is_some_and(Held::has_footage);
            if self.handover.keep_apart && footage {
                if let Some(held) = self.held.take() {
                    tracing::info!("keeping the footage from before the change apart");
                    self.set_previous(held);
                }
            } else {
                self.drop_previous();
            }
        }
        if let Some(held) = self.held.as_mut() {
            let roomy = held.store.max_bytes() >= store.max_bytes() && held.keep == keep;
            if held.store.same_kind(&store) && (roomy || self.saves.busy()) {
                if !resume {
                    held.buffer.clear();
                    held.tracks.clear();
                    held.end = None;
                }
                return Ok(());
            }
            if resume && held.has_footage() {
                if !self.handover.restarting_video {
                    return self.move_buffer(store, keep);
                }
                if let Some(held) = self.held.take() {
                    tracing::info!(
                        "the video settings changed, keeping the footage from before apart"
                    );
                    self.set_previous(held);
                }
            } else {
                self.retire_buffer();
            }
        }
        let buffer = self.open_buffer(&store, keep)?;
        self.held = Some(Held::new(buffer, store, keep));
        Ok(())
    }

    fn open_buffer(&mut self, store: &Store, keep: Hns) -> std::io::Result<Box<dyn Buffer>> {
        match self.backends.buffer.open(store.clone(), keep) {
            Ok(buffer) => Ok(buffer),
            Err(err) if self.held.is_some() || self.previous.is_some() => {
                tracing::warn!(
                    "couldn't open a new replay buffer next to the old one, letting the old footage go: {err}"
                );
                self.drop_previous();
                self.retire_buffer();
                self.backends.buffer.open(store.clone(), keep)
            }
            Err(err) => Err(err),
        }
    }

    fn move_buffer(&mut self, store: Store, keep: Hns) -> std::io::Result<()> {
        let buffer = match self.backends.buffer.open(store.clone(), keep) {
            Ok(buffer) => buffer,
            Err(err) => return self.start_over(store, keep, err),
        };
        let Some(held) = self.held.as_mut() else {
            self.held = Some(Held::new(buffer, store, keep));
            return Ok(());
        };
        for track in &held.tracks {
            buffer.set_track(track.clone());
        }
        let moved = match held.buffer.shared_packets() {
            Some(packets) => {
                let mut moved = 0;
                for packet in packets {
                    if let Err(err) = buffer.push(packet) {
                        tracing::warn!("couldn't write the replay buffer while moving it: {err}");
                        break;
                    }
                    moved += 1;
                }
                moved
            }
            None => copy_packets(held.buffer.as_ref(), buffer.as_ref()),
        };
        tracing::info!("moved {moved} packets into the resized replay buffer");
        let old = std::mem::replace(&mut held.buffer, buffer);
        held.store = store;
        held.keep = keep;
        self.retire(old);
        Ok(())
    }

    fn start_over(
        &mut self,
        store: Store,
        keep: Hns,
        error: std::io::Error,
    ) -> std::io::Result<()> {
        tracing::warn!(
            "couldn't open a new replay buffer next to the old one, letting the old footage go: {error}"
        );
        self.drop_previous();
        let Some(old) = self.held.take() else {
            return Err(error);
        };
        self.retire(old.buffer);
        let buffer = self.backends.buffer.open(store.clone(), keep)?;
        for track in &old.tracks {
            buffer.set_track(track.clone());
        }
        self.held = Some(Held {
            game: old.game,
            video_scale: old.video_scale,
            end: old.end,
            tracks: old.tracks,
            ..Held::new(buffer, store, keep)
        });
        if let Some(session) = &self.session {
            session.video.request_keyframe();
        }
        Ok(())
    }

    pub(super) fn retire_buffer(&mut self) {
        if let Some(held) = self.held.take() {
            self.retire(held.buffer);
        }
        self.linger_until = None;
    }

    pub(super) fn drop_buffer(&mut self) {
        self.drop_previous();
        if let Some(held) = self.held.take() {
            held.buffer.clear();
            drop(held);
            self.backends.platform.trim_memory();
        }
        self.linger_until = None;
    }

    pub(super) fn begin_linger(&mut self, now: Hns) {
        if self.held.is_none() {
            return;
        }
        let keep = Duration::from_secs(u64::from(self.config.settings.buffer.keep_after_game_s));
        self.linger_until = Some(after(now, keep));
        self.expire_linger(now);
    }

    pub(super) fn expire_linger(&mut self, now: Hns) {
        let expired = self.linger_until.is_some_and(|until| until <= now);
        if expired && self.session.is_none() && !self.saves.busy() && !self.paused && !self.away {
            tracing::info!("replay buffer released");
            self.drop_buffer();
        }
    }
}

fn copy_packets(from: &dyn Buffer, to: &dyn Buffer) -> usize {
    let mut source = match from.snapshot(f64::INFINITY) {
        Ok(source) => source,
        Err(err) => {
            tracing::warn!("couldn't read the replay buffer while moving it: {err}");
            return 0;
        }
    };
    let mut data = Vec::new();
    let mut moved = 0;
    for index in 0..source.packets().len() {
        let info = source.packets()[index];
        if let Err(err) = source.read(index, &mut data) {
            tracing::warn!("couldn't read the replay buffer while moving it: {err}");
            break;
        }
        let packet = Packet {
            track: info.track,
            pts: info.pts,
            dts: info.dts,
            duration: info.duration,
            keyframe: info.keyframe,
            data: data.as_slice().into(),
        };
        if let Err(err) = to.push(packet) {
            tracing::warn!("couldn't write the replay buffer while moving it: {err}");
            break;
        }
        moved += 1;
    }
    moved
}
