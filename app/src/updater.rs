use std::path::PathBuf;
use std::time::Duration;

use bt_core::ipc::{UpdateState, UpdateStatus};
use bt_core::settings::{UpdateChannel, Updates};
use bt_update::{Channel, Expected, Finished, Kind, Package, State, Version};

use crate::shell::Note;
use crate::text;

pub const FIRST_CHECK: Duration = Duration::from_secs(120);
pub const CHECK_EVERY: Duration = Duration::from_hours(24);
pub const RETRY_WHILE_BUSY: Duration = Duration::from_mins(15);
pub const RECHECK_SOON: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub version: String,
    pub notes: String,
    pub file: PathBuf,
    pub expected: Expected,
    pub package: Package,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    NotUpdatable,
    UpToDate,
    Unreachable(String),
    Failed(String),
    Ready(Ready),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateInput {
    Timer,
    Downloading(String),
    Checked(Checked),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub channel: Channel,
    pub skipped: Option<String>,
}

pub trait UpdateIo {
    fn can_update(&self) -> bool;
    fn schedule(&mut self, after: Duration);
    fn check(&mut self, ask: Ask);
    fn apply(&mut self, ready: &Ready) -> Result<(), String>;
    fn load_state(&mut self) -> State;
    fn save_state(&mut self, state: &State);
    fn take_finished(&mut self) -> Option<Finished>;
    fn log_path(&self) -> String;
}

pub struct NoUpdates;

impl UpdateIo for NoUpdates {
    fn can_update(&self) -> bool {
        false
    }
    fn schedule(&mut self, _: Duration) {}
    fn check(&mut self, _: Ask) {}
    fn apply(&mut self, _: &Ready) -> Result<(), String> {
        Err(text::UPDATES_UNAVAILABLE.into())
    }
    fn load_state(&mut self) -> State {
        State::default()
    }
    fn save_state(&mut self, _: &State) {}
    fn take_finished(&mut self) -> Option<Finished> {
        None
    }
    fn log_path(&self) -> String {
        String::new()
    }
}

#[derive(Default)]
pub struct Changes {
    pub changed: bool,
    pub notes: Vec<Note>,
    pub quit: bool,
}

impl Changes {
    fn changed() -> Changes {
        Changes {
            changed: true,
            ..Changes::default()
        }
    }
}

#[derive(Default)]
struct Queued {
    stale: bool,
    recheck: bool,
}

pub struct Updater {
    io: Box<dyn UpdateIo>,
    status: UpdateStatus,
    ready: Option<Ready>,
    checking: bool,
    asked: bool,
    queued: Queued,
    state: State,
}

fn channel(updates: &Updates) -> Channel {
    match updates.channel {
        UpdateChannel::Stable => Channel::Stable,
        UpdateChannel::Beta => Channel::Beta,
    }
}

fn belongs(version: &str, channel: Channel) -> bool {
    channel == Channel::Beta || Version::parse(version).is_some_and(|ver| ver.kind == Kind::Stable)
}

impl Updater {
    #[must_use]
    pub fn new(mut io: Box<dyn UpdateIo>) -> Updater {
        let state = io.load_state();
        let status = UpdateStatus {
            current: bt_core::version::VERSION.to_string(),
            can_update: io.can_update(),
            ..UpdateStatus::default()
        };
        Updater {
            io,
            status,
            ready: None,
            checking: false,
            asked: false,
            queued: Queued::default(),
            state,
        }
    }

    #[must_use]
    pub fn status(&self) -> UpdateStatus {
        self.status.clone()
    }

    #[must_use]
    pub fn ready_version(&self) -> Option<&str> {
        self.ready.as_ref().map(|ready| ready.version.as_str())
    }

    pub fn start(&mut self) -> Changes {
        let mut changes = Changes::default();
        match self.io.take_finished() {
            Some(Finished::Updated { version, notes }) => {
                tracing::info!("updated to {version}");
                changes.notes.push(Note {
                    title: text::note_updated_title(&version),
                    body: if notes.trim().is_empty() {
                        text::NOTE_UPDATED_BODY.to_string()
                    } else {
                        notes
                    },
                    open: None,
                });
            }
            Some(Finished::NotUpdated(version)) => {
                tracing::warn!("the update to {version} didn't finish");
                changes.notes.push(Note {
                    title: text::NOTE_NOT_UPDATED_TITLE.into(),
                    body: text::note_not_updated_body(
                        &version,
                        &self.status.current,
                        &self.io.log_path(),
                    ),
                    open: None,
                });
            }
            None => {}
        }
        if self.status.can_update {
            self.io.schedule(FIRST_CHECK);
        }
        changes
    }

    pub fn handle(&mut self, input: UpdateInput, busy: bool, updates: &Updates) -> Changes {
        match input {
            UpdateInput::Timer => self.timer(busy, updates),
            UpdateInput::Downloading(version) => {
                if !self.asked {
                    return Changes::default();
                }
                self.status.state = UpdateState::Downloading;
                self.status.version = Some(version);
                Changes::changed()
            }
            UpdateInput::Checked(result) => self.checked(result, updates),
        }
    }

    fn timer(&mut self, busy: bool, updates: &Updates) -> Changes {
        if !self.status.can_update || self.checking {
            return Changes::default();
        }
        let recheck = std::mem::take(&mut self.queued.recheck);
        if !updates.check || (self.ready.is_some() && !recheck) {
            self.io.schedule(CHECK_EVERY);
            return Changes::default();
        }
        if busy {
            tracing::info!("update check put off while a game is recording");
            self.queued.recheck = recheck;
            self.io.schedule(RETRY_WHILE_BUSY);
            return Changes::default();
        }
        self.begin(updates);
        Changes::default()
    }

    fn begin(&mut self, updates: &Updates) {
        self.checking = true;
        self.io.check(Ask {
            channel: channel(updates),
            skipped: self.state.skipped.clone(),
        });
    }

    pub fn check_now(&mut self, updates: &Updates) -> Changes {
        if !self.status.can_update {
            self.status.state = UpdateState::Idle;
            return Changes::changed();
        }
        self.asked = true;
        self.status.state = UpdateState::Checking;
        self.status.notes.clear();
        self.status.version = None;
        self.ready = None;
        if !self.checking {
            self.begin(updates);
        }
        Changes::changed()
    }

    pub fn settings_changed(&mut self, before: &Updates, after: &Updates) -> Changes {
        let moved = before.channel != after.channel;
        let turned_on = after.check && !before.check;
        if !self.status.can_update || (!moved && !turned_on) {
            return Changes::default();
        }
        let mut changes = Changes::default();
        if moved {
            tracing::info!("update channel changed to {:?}", after.channel);
            let now = channel(after);
            if self.checking {
                self.queued.stale = true;
                if self.asked {
                    self.status.state = UpdateState::Checking;
                    self.status.version = None;
                    self.status.notes.clear();
                    changes.changed = true;
                }
            }
            if self
                .ready
                .as_ref()
                .is_some_and(|ready| !belongs(&ready.version, now))
            {
                self.ready = None;
                self.status.state = UpdateState::Idle;
                self.status.version = None;
                self.status.notes.clear();
                changes.changed = true;
            }
        }
        if after.check && !self.checking {
            self.queued.recheck = true;
            self.io.schedule(RECHECK_SOON);
        }
        changes
    }

    fn checked(&mut self, result: Checked, updates: &Updates) -> Changes {
        self.checking = false;
        if std::mem::take(&mut self.queued.stale) && result != Checked::NotUpdatable {
            tracing::info!("dropping an update check made for the old channel");
            if self.asked {
                self.begin(updates);
            } else if updates.check {
                self.queued.recheck = true;
                self.io.schedule(RECHECK_SOON);
            } else {
                self.io.schedule(CHECK_EVERY);
            }
            return Changes::default();
        }
        let asked = std::mem::take(&mut self.asked);
        self.queued.recheck = false;
        let mut changes = Changes::changed();
        match result {
            Checked::NotUpdatable => {
                self.status.can_update = false;
                self.status.state = UpdateState::Idle;
                return changes;
            }
            Checked::UpToDate => {
                self.ready = None;
                self.status.state = UpdateState::UpToDate;
                self.status.version = None;
                self.status.notes.clear();
            }
            Checked::Unreachable(err) => {
                tracing::info!("update check couldn't reach the feed: {err}");
                if asked {
                    self.status.state = UpdateState::Unreachable;
                    self.status.notes.clear();
                } else {
                    changes.changed = false;
                }
            }
            Checked::Failed(err) => {
                tracing::warn!("update check failed: {err}");
                if asked {
                    self.status.state = UpdateState::Failed;
                    self.status.notes = text::update_check_failed(&err);
                } else {
                    changes.changed = false;
                }
            }
            Checked::Ready(ready) => {
                if self.state.skipped.as_deref() == Some(ready.version.as_str()) {
                    self.ready = None;
                    self.status.state = UpdateState::UpToDate;
                    self.status.version = None;
                    self.status.notes.clear();
                } else {
                    self.status.state = UpdateState::Ready;
                    self.status.version = Some(ready.version.clone());
                    self.status.notes.clone_from(&ready.notes);
                    if self.state.notified.as_deref() != Some(ready.version.as_str()) {
                        changes.notes.push(Note {
                            title: text::note_update_ready_title(&ready.version),
                            body: text::NOTE_UPDATE_READY_BODY.into(),
                            open: None,
                        });
                        self.state.notified = Some(ready.version.clone());
                        self.io.save_state(&self.state);
                    }
                    self.ready = Some(ready);
                }
            }
        }
        self.io.schedule(CHECK_EVERY);
        changes
    }

    pub fn apply(&mut self) -> Changes {
        let Some(ready) = self.ready.clone() else {
            return Changes::default();
        };
        match self.io.apply(&ready) {
            Ok(()) => {
                tracing::info!("restarting to update to {}", ready.version);
                Changes {
                    quit: true,
                    ..Changes::default()
                }
            }
            Err(err) => {
                tracing::error!("couldn't start the update to {}: {err}", ready.version);
                self.status.state = UpdateState::Failed;
                self.status.notes = text::update_apply_failed(&err);
                Changes::changed()
            }
        }
    }

    pub fn skip(&mut self, version: &str) -> Changes {
        self.state.skipped = Some(version.to_string());
        self.io.save_state(&self.state);
        if self.ready_version() == Some(version) || self.status.version.as_deref() == Some(version)
        {
            self.ready = None;
            self.status.state = UpdateState::Idle;
            self.status.version = None;
            self.status.notes.clear();
        }
        Changes::changed()
    }
}
