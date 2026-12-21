use std::time::Duration;

use bt_core::clock::Hns;
use bt_core::ipc::{Event, ProblemKey};
use bt_video::Target;

use super::{Core, after};
use crate::problems;

pub(crate) const MINIMIZED_CHECK: Duration = Duration::from_secs(1);
pub(crate) const RESTORE_AFTER_SECS: u32 = 5;
const RESTORE_CHECK: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Minimized {
    next_check: Option<Hns>,
    is_seen: bool,
    restore_at: Option<Hns>,
    check_restore_at: Option<Hns>,
}

impl Core {
    fn watched_window(&self) -> Option<isize> {
        match self.session.as_ref()?.spec.video.target {
            Target::Window(window) => Some(window),
            Target::Monitor(_) | Target::PrimaryMonitor => None,
        }
    }

    pub(super) fn minimized_check_at(&self) -> Option<Hns> {
        let started = self.session.as_ref()?.started;
        self.watched_window().map(|_| {
            self.minimized
                .next_check
                .unwrap_or_else(|| after(started, MINIMIZED_CHECK))
        })
    }

    pub(super) fn forget_minimized(&mut self) {
        self.minimized = Minimized::default();
        problems::clear(&mut self.problems, ProblemKey::Minimized);
    }

    pub(super) fn check_minimized(&mut self, now: Hns) {
        let Some(window) = self.watched_window() else {
            if self.minimized.is_seen {
                self.forget_minimized();
            }
            return;
        };
        if self.minimized_check_at().is_none_or(|due| due > now) {
            return;
        }
        self.minimized.next_check = Some(after(now, MINIMIZED_CHECK));
        let game = self
            .live_game()
            .map_or_else(|| "The game".to_string(), |live| live.name.clone());
        if !self.backends.platform.window_minimized(window) {
            if self.minimized.is_seen {
                tracing::info!("{game}'s window isn't minimized anymore");
                self.minimized.is_seen = false;
                self.minimized.restore_at = None;
                self.minimized.check_restore_at = None;
                problems::clear(&mut self.problems, ProblemKey::Minimized);
            }
            return;
        }
        let restore = self.config.settings.capture.restore_minimized;
        if !self.minimized.is_seen {
            self.minimized.is_seen = true;
            self.minimized.restore_at =
                restore.then(|| after(now, Duration::from_secs(u64::from(RESTORE_AFTER_SECS))));
            tracing::info!(
                "{game}'s window is minimized, so the capture only gets a still picture"
            );
            problems::set(
                &mut self.problems,
                problems::window_minimized(&game, restore),
            );
            self.emit(Event::WindowMinimized {
                game,
                restore_in: restore.then_some(RESTORE_AFTER_SECS),
            });
            return;
        }
        if self
            .minimized
            .check_restore_at
            .is_some_and(|due| due <= now)
        {
            self.minimized.check_restore_at = None;
            tracing::warn!("{game}'s window is still minimized after the restore");
            problems::set(&mut self.problems, problems::window_restore_failed(&game));
            return;
        }
        if self.minimized.restore_at.is_none_or(|due| due > now) {
            return;
        }
        self.minimized.restore_at = None;
        if !restore {
            problems::set(&mut self.problems, problems::window_minimized(&game, false));
            return;
        }
        if self.backends.platform.restore_behind(window) {
            tracing::info!("restored {game}'s minimized window behind the others");
            self.minimized.check_restore_at = Some(after(now, RESTORE_CHECK));
            self.emit(Event::WindowRestored { game });
        } else {
            tracing::warn!("couldn't restore {game}'s minimized window");
            problems::set(&mut self.problems, problems::window_restore_failed(&game));
        }
    }
}
