use std::time::Duration;

use bt_core::game::{DetectEvent, Game};

use super::{
    Detector, END_AFTER_EXIT, END_AFTER_LOW, GraphicsProbe, MAX_ANCESTORS, PROBE_FOR,
    REFRESH_PROCESSES, REFRESH_UNWATCHED, RESCAN_AFTER, Running, START_AFTER, Tracked, qualifies,
};
use crate::lists;
use crate::score::{
    GPU_BUSY, GPU_BUSY_PERCENT, GRAPHICS_API, KEEP_SCORE, Known, START_SCORE, Signal,
    covers_monitor, score_into,
};

impl Detector {
    fn process_alive(&self, pid: u32, name: &str) -> bool {
        self.index
            .get(&pid)
            .and_then(|&index| self.processes.get(index))
            .is_some_and(|process| self.processes.name(process) == name)
    }

    pub(super) fn snapshot(&mut self) {
        self.system.windows(&mut self.windows);
        let own = self.system.own_pid();
        let new_owner = self.windows.iter().any(|window| {
            window.pid != own
                && !self.tracked.contains_key(&window.pid)
                && qualifies(window, self.windows.class(window))
        });
        let since = self.snapshot_at.map(|at| self.now.saturating_sub(at));
        let stale = since.is_none_or(|elapsed| elapsed >= REFRESH_PROCESSES);
        let close = self.running.iter().any(|running| running.watch.is_none())
            || self.tracked.values().any(|tracked| {
                tracked.watch.is_none() && (tracked.score > 0 || tracked.above_since.is_some())
            });
        let gone = self.tracked.values().any(|tracked| {
            tracked.watch.is_none()
                && tracked.window != 0
                && !self
                    .windows
                    .iter()
                    .any(|window| window.hwnd == tracked.window)
        });
        let idle = self.tracked.values().any(|tracked| tracked.watch.is_none())
            && since.is_none_or(|elapsed| elapsed >= REFRESH_UNWATCHED);
        if new_owner || stale || close || gone || idle {
            self.system.processes(&mut self.processes);
            self.index.clear();
            for (index, process) in self.processes.iter().enumerate() {
                self.index.insert(process.pid, index);
            }
            self.snapshot_at = Some(self.now);
        }
        self.scratch.clear();
        for (&pid, tracked) in &self.tracked {
            let alive = match &tracked.watch {
                Some(watch) => !watch.exited(),
                None => self.process_alive(pid, &tracked.name),
            };
            if !alive {
                self.scratch.push(pid);
            }
        }
        for index in 0..self.scratch.len() {
            let pid = self.scratch[index];
            if let Some(tracked) = self.tracked.remove(&pid)
                && tracked.gpu.is_sampling()
            {
                self.system.release_gpu(pid);
            }
        }
        for tracked in self.tracked.values_mut() {
            tracked.visible = false;
            tracked.covers_now = false;
            tracked.window = 0;
            tracked.window_area = 0;
        }
        let foreground = self.system.foreground();
        let mut foreground_pid = 0;
        for window in self.windows.iter() {
            if window.hwnd == foreground && foreground != 0 {
                foreground_pid = window.pid;
            }
            if window.pid == own || !qualifies(window, self.windows.class(window)) {
                continue;
            }
            if !self.tracked.contains_key(&window.pid) {
                if self.scratch.contains(&window.pid) {
                    continue;
                }
                let Some(process) = self
                    .index
                    .get(&window.pid)
                    .and_then(|&index| self.processes.get(index))
                else {
                    continue;
                };
                let mut tracked = Tracked::new(self.processes.name(process));
                tracked.watch = self.system.watch(window.pid);
                self.tracked.insert(window.pid, tracked);
            }
            let Some(tracked) = self.tracked.get_mut(&window.pid) else {
                continue;
            };
            tracked.visible = true;
            let area = window.rect.area();
            if window.hwnd == foreground {
                tracked.window = window.hwnd;
                tracked.window_area = i64::MAX;
            } else if area > tracked.window_area {
                tracked.window = window.hwnd;
                tracked.window_area = area;
            }
            if covers_monitor(window) {
                tracked.covers_now = true;
            }
        }
        let changed = foreground_pid != self.foreground_pid;
        self.foreground_pid = foreground_pid;
        if changed {
            self.probe_until = Some(self.now + PROBE_FOR);
        }
    }

    pub(super) fn is_running(&self, pid: u32) -> bool {
        self.running.iter().any(|running| running.game.pid == pid)
    }

    pub(super) fn evaluate(&mut self, now: Duration) {
        let mut d3d_fullscreen: Option<bool> = None;
        let mut want_rescan = false;
        let mut probing = false;
        let Detector {
            tracked,
            system,
            knowledge,
            always,
            never,
            own_exe,
            generation,
            foreground_pid,
            running: games,
            ..
        } = self;
        for (&pid, item) in tracked.iter_mut() {
            let running = games.iter().any(|game| game.game.pid == pid);
            if !item.visible && !running {
                item.above_since = None;
                continue;
            }
            if !item.path_read {
                item.read_path(pid, system.as_mut());
            }
            if item.generation != *generation {
                item.generation = *generation;
                item.known = Known::evaluate(&item.norm, always, never, own_exe, knowledge);
                item.apply_package();
            }
            if item.visible {
                item.seen.set(Signal::CoversMonitor, item.covers_now);
            }
            let foreground = pid == *foreground_pid && item.visible;
            if foreground {
                let exclusive = *d3d_fullscreen.get_or_insert_with(|| system.d3d_fullscreen());
                item.seen.set(Signal::ExclusiveFullscreen, exclusive);
            }
            let mut signals = item.known.signals();
            for signal in [Signal::ExclusiveFullscreen, Signal::CoversMonitor] {
                signals.flags.set(signal, item.seen.has(signal));
            }
            if foreground && matches!(item.graphics, GraphicsProbe::Unread) {
                let without = score_into(&signals, &mut item.reasons);
                let best = without + GRAPHICS_API + GPU_BUSY;
                if (without < START_SCORE && best >= START_SCORE)
                    || (running && without < KEEP_SCORE && best >= KEEP_SCORE)
                {
                    item.graphics = GraphicsProbe::Read(system.graphics_api(pid));
                }
            }
            signals.flags.set(
                Signal::GraphicsApi,
                matches!(item.graphics, GraphicsProbe::Read(Some(true))),
            );
            let base = score_into(&signals, &mut item.reasons);
            let gpu_matters = (base < START_SCORE && base + GPU_BUSY >= START_SCORE)
                || (running && base < KEEP_SCORE && base + GPU_BUSY >= KEEP_SCORE);
            if foreground && gpu_matters && !item.known.flags.has(Signal::Never) {
                let value = system.gpu_3d(pid);
                item.gpu.record(now, value);
                if let Some(average) = item.gpu.average() {
                    item.seen.set(Signal::GpuBusy, average > GPU_BUSY_PERCENT);
                }
                probing = true;
            } else if item.gpu.is_sampling() {
                system.release_gpu(pid);
                item.gpu.reset();
            }
            signals
                .flags
                .set(Signal::GpuBusy, item.seen.has(Signal::GpuBusy));
            item.score = score_into(&signals, &mut item.reasons);
            if item.score >= START_SCORE && item.visible {
                item.above_since.get_or_insert(now);
            } else {
                item.above_since = None;
            }
            if item.score > 0 && item.product.is_none() && item.path_read && item.exe != item.name {
                item.product = Some(super::Lookup {
                    name: system
                        .product_name(&item.exe)
                        .map(|name| name.trim().to_string())
                        .filter(|name| !lists::is_generic_product(name)),
                });
            }
            if foreground && item.known.is_unknown() && base >= KEEP_SCORE {
                want_rescan = true;
            }
        }
        if !probing {
            self.probe_until = None;
        }
        let stale = self
            .loaded_at
            .is_none_or(|at| now.saturating_sub(at) >= RESCAN_AFTER);
        if want_rescan && stale && self.loading.is_none() {
            self.start_load();
        }
    }

    pub(super) fn update_running(&mut self, now: Duration, events: &mut Vec<DetectEvent>) {
        let mut index = 0;
        while index < self.running.len() {
            let pid = self.running[index].game.pid;
            let alive = match &self.running[index].watch {
                Some(watch) => !watch.exited(),
                None => self.process_alive(pid, &self.running[index].name),
            };
            let running = &mut self.running[index];
            let tracked = self.tracked.get(&pid);
            let old_window = running.game.window;
            if let Some(window) = tracked
                .map(|entry| entry.window)
                .filter(|&hwnd| hwnd != 0 && hwnd != old_window)
                && !self
                    .windows
                    .iter()
                    .any(|win| win.hwnd == old_window && win.pid == pid)
            {
                tracing::info!("{} moved to window {window:#x}", running.game.name);
                running.game.window = window;
            }
            let end = if !alive {
                let at = *running.exited_at.get_or_insert(now);
                now.saturating_sub(at) >= END_AFTER_EXIT
            } else if tracked.is_some_and(|entry| entry.known.flags.has(Signal::Never)) {
                true
            } else {
                let score = tracked.map_or(i32::MIN, |entry| entry.score);
                if score < KEEP_SCORE {
                    let since = *running.low_since.get_or_insert(now);
                    now.saturating_sub(since) >= END_AFTER_LOW
                } else {
                    running.low_since = None;
                    false
                }
            };
            if end {
                let running = self.running.remove(index);
                tracing::info!("game ended: {} ({})", running.game.name, running.game.exe);
                events.push(DetectEvent::Ended { game: running.game });
            } else {
                index += 1;
            }
        }
    }

    fn ancestors(&self, pid: u32) -> impl Iterator<Item = u32> + '_ {
        let mut current = pid;
        std::iter::from_fn(move || {
            let process = self
                .index
                .get(&current)
                .and_then(|&index| self.processes.get(index))?;
            let parent = process.parent;
            if parent == 0 || parent == current {
                return None;
            }
            current = parent;
            Some(parent)
        })
        .take(MAX_ANCESTORS)
    }

    fn has_game_descendant(&self, pid: u32) -> bool {
        self.tracked.iter().any(|(&other, entry)| {
            other != pid
                && entry.visible
                && entry.score >= START_SCORE
                && self.ancestors(other).any(|ancestor| ancestor == pid)
        })
    }

    pub(super) fn start_games(&mut self, now: Duration, events: &mut Vec<DetectEvent>) {
        self.starts.clear();
        for (&pid, entry) in &self.tracked {
            if let Some(since) = entry.above_since
                && !self.is_running(pid)
            {
                self.starts.push((since, pid));
            }
        }
        self.starts.sort_unstable();
        let mut index = 0;
        while index < self.starts.len() {
            let (since, pid) = self.starts[index];
            index += 1;
            let parent_game = self
                .ancestors(pid)
                .find(|&ancestor| self.is_running(ancestor));
            let ready = parent_game.is_some()
                || (now.saturating_sub(since) >= START_AFTER && !self.has_game_descendant(pid));
            if !ready {
                continue;
            }
            if let Some(parent) = parent_game
                && let Some(at) = self.running.iter().position(|game| game.game.pid == parent)
            {
                let replaced = self.running.remove(at);
                tracing::info!("game handed over from {} to pid {pid}", replaced.game.exe);
                events.push(DetectEvent::Ended {
                    game: replaced.game,
                });
            }
            let Some(entry) = self.tracked.get(&pid) else {
                continue;
            };
            let game = Game {
                pid,
                exe: entry.exe.clone(),
                name: entry.display_name(),
                window: entry.window,
                score: entry.score,
                reasons: entry
                    .reasons
                    .iter()
                    .map(std::string::ToString::to_string)
                    .collect(),
            };
            let name = entry.name.clone();
            tracing::info!(
                "game started: {} ({}) score {} [{}]",
                game.name,
                game.exe,
                game.score,
                entry.reasons.join(", ")
            );
            let watch = self.system.watch(pid);
            events.push(DetectEvent::Started { game: game.clone() });
            self.running.push(Running {
                game,
                name,
                watch,
                exited_at: None,
                low_since: None,
            });
        }
    }
}
