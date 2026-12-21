use crate::knowledge::{Knowledge, Store};
use crate::lists;
use crate::names::UserList;
use crate::system::Window;

pub(crate) const START_SCORE: i32 = 5;
pub(crate) const KEEP_SCORE: i32 = 2;

pub(crate) const ALWAYS: i32 = 10;
pub(crate) const LIBRARY: i32 = 5;
pub(crate) const GAME_BAR: i32 = 5;
pub(crate) const DISCORD: i32 = 4;
pub(crate) const EXCLUSIVE_FULLSCREEN: i32 = 3;
pub(crate) const COVERS_MONITOR: i32 = 2;
pub(crate) const GPU_BUSY: i32 = 2;
pub(crate) const GRAPHICS_API: i32 = 1;
pub(crate) const LAUNCHER: i32 = -5;
pub(crate) const NOT_A_GAME: i32 = -100;
pub(crate) const NEVER: i32 = -1000;

pub(crate) const GPU_BUSY_PERCENT: f64 = 10.0;
const COVER_SLACK: i32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Signal {
    Always,
    Never,
    NotAGame,
    Launcher,
    GameBar,
    DiscordGame,
    DiscordLauncher,
    ExclusiveFullscreen,
    CoversMonitor,
    GpuBusy,
    GraphicsApi,
}

impl Signal {
    fn bit(self) -> u16 {
        match self {
            Signal::Always => 1,
            Signal::Never => 2,
            Signal::NotAGame => 4,
            Signal::Launcher => 8,
            Signal::GameBar => 16,
            Signal::DiscordGame => 32,
            Signal::DiscordLauncher => 64,
            Signal::ExclusiveFullscreen => 128,
            Signal::CoversMonitor => 256,
            Signal::GpuBusy => 512,
            Signal::GraphicsApi => 1024,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SignalSet(u16);

impl SignalSet {
    pub(crate) fn has(self, signal: Signal) -> bool {
        self.0 & signal.bit() != 0
    }

    pub(crate) fn set(&mut self, signal: Signal, on: bool) {
        if on {
            self.0 |= signal.bit();
        } else {
            self.0 &= !signal.bit();
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Signals {
    pub flags: SignalSet,
    pub library: Option<Store>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Score {
    pub total: i32,
    pub reasons: Vec<&'static str>,
}

pub(crate) fn score_into(signals: &Signals, reasons: &mut Vec<&'static str>) -> i32 {
    reasons.clear();
    let mut total = 0;
    let mut add = |on: bool, points: i32, reason: &'static str| {
        if on {
            total += points;
            if !reasons.contains(&reason) {
                reasons.push(reason);
            }
        }
    };
    let flags = signals.flags;
    let always = flags.has(Signal::Always);
    add(flags.has(Signal::Never), NEVER, "On your never list");
    add(always, ALWAYS, "On your always list");
    add(
        flags.has(Signal::NotAGame) && !always,
        NOT_A_GAME,
        "Known app, not a game",
    );
    if let Some(store) = signals.library {
        add(true, LIBRARY, store.reason());
    }
    add(
        flags.has(Signal::GameBar),
        GAME_BAR,
        "Windows Game Bar knows it",
    );
    add(flags.has(Signal::DiscordGame), DISCORD, "Discord knows it");
    add(
        (flags.has(Signal::Launcher) || flags.has(Signal::DiscordLauncher)) && !always,
        LAUNCHER,
        "A game launcher",
    );
    add(
        flags.has(Signal::ExclusiveFullscreen),
        EXCLUSIVE_FULLSCREEN,
        "Exclusive fullscreen",
    );
    add(
        flags.has(Signal::CoversMonitor),
        COVERS_MONITOR,
        "Fullscreen",
    );
    add(flags.has(Signal::GpuBusy), GPU_BUSY, "Busy on the GPU");
    add(
        flags.has(Signal::GraphicsApi),
        GRAPHICS_API,
        "Uses 3D graphics",
    );
    total
}

pub(crate) fn covers_monitor(window: &Window) -> bool {
    let Window { rect, monitor, .. } = *window;
    if window.style.maximized && window.style.bordered || monitor.area() == 0 {
        return false;
    }
    (rect.left - monitor.left).abs() <= COVER_SLACK
        && (rect.top - monitor.top).abs() <= COVER_SLACK
        && (rect.right - monitor.right).abs() <= COVER_SLACK
        && (rect.bottom - monitor.bottom).abs() <= COVER_SLACK
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Known {
    pub flags: SignalSet,
    pub library: Option<Store>,
    pub library_name: Option<String>,
    pub discord_name: Option<String>,
}

impl Known {
    pub(crate) fn evaluate(
        path: &str,
        always: &UserList,
        never: &UserList,
        own_exe: &str,
        knowledge: &Knowledge,
    ) -> Known {
        let install = knowledge.install(path);
        let discord = knowledge.discord(path);
        let mut flags = SignalSet::default();
        flags.set(Signal::Always, always.matches(path));
        flags.set(Signal::Never, never.matches(path));
        flags.set(Signal::NotAGame, lists::is_not_a_game(path, own_exe));
        flags.set(Signal::Launcher, lists::is_launcher(path));
        flags.set(Signal::GameBar, knowledge.known_to_game_bar(path));
        flags.set(
            Signal::DiscordLauncher,
            discord.is_some_and(|(_, launcher)| launcher),
        );
        Known {
            flags,
            library: install.map(|install| install.store),
            library_name: install.and_then(|install| install.name.clone()),
            discord_name: discord
                .filter(|(_, launcher)| !launcher)
                .map(|(name, _)| name.to_string()),
        }
    }

    pub(crate) fn is_unknown(&self) -> bool {
        *self == Known::default()
    }

    pub(crate) fn signals(&self) -> Signals {
        let mut flags = self.flags;
        flags.set(Signal::DiscordGame, self.discord_name.is_some());
        Signals {
            flags,
            library: self.library,
        }
    }
}
