use std::path::Path;
use std::time::Duration;

use bt_core::ipc::{Command, Event, Page, ProblemKey, Status};
use bt_core::settings::{HotkeySpec, Hotkeys, Settings, Voice};
use bt_voice::Said;

use crate::updater::UpdateInput;

pub trait Engine {
    fn command(&self, command: Command);
    fn foreground_changed(&self);
    fn status(&self) -> Status;
    fn shutdown(self: Box<Self>);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    SaveClip,
    ToggleRecording,
    OpenLibrary,
}

impl HotkeyAction {
    pub const ALL: [HotkeyAction; 3] = [
        HotkeyAction::SaveClip,
        HotkeyAction::ToggleRecording,
        HotkeyAction::OpenLibrary,
    ];

    #[must_use]
    pub fn id(self) -> i32 {
        match self {
            HotkeyAction::SaveClip => 1,
            HotkeyAction::ToggleRecording => 2,
            HotkeyAction::OpenLibrary => 3,
        }
    }

    #[must_use]
    pub fn from_id(id: i32) -> Option<HotkeyAction> {
        HotkeyAction::ALL
            .into_iter()
            .find(|action| action.id() == id)
    }

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            HotkeyAction::SaveClip => "save_clip",
            HotkeyAction::ToggleRecording => "toggle_recording",
            HotkeyAction::OpenLibrary => "open_library",
        }
    }

    #[must_use]
    pub fn keys(self, hotkeys: &Hotkeys) -> &str {
        match self {
            HotkeyAction::SaveClip => &hotkeys.save_clip,
            HotkeyAction::ToggleRecording => &hotkeys.toggle_recording,
            HotkeyAction::OpenLibrary => &hotkeys.open_library,
        }
    }

    #[must_use]
    pub fn problem_key(self) -> String {
        ProblemKey::hotkey(self.key())
    }
}

const FIRST_MENU_ID: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuItem {
    SaveClip,
    PauseResume,
    OpenLibrary,
    Settings,
    Quit,
    Update,
}

impl MenuItem {
    pub const ALL: [MenuItem; 6] = [
        MenuItem::SaveClip,
        MenuItem::PauseResume,
        MenuItem::OpenLibrary,
        MenuItem::Settings,
        MenuItem::Quit,
        MenuItem::Update,
    ];

    #[must_use]
    pub fn id(self) -> u32 {
        FIRST_MENU_ID
            + match self {
                MenuItem::SaveClip => 0,
                MenuItem::PauseResume => 1,
                MenuItem::OpenLibrary => 2,
                MenuItem::Settings => 3,
                MenuItem::Quit => 4,
                MenuItem::Update => 5,
            }
    }

    #[must_use]
    pub fn from_id(id: u32) -> Option<MenuItem> {
        MenuItem::ALL.into_iter().find(|item| item.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Command(Command),
    Event(Event),
    Hotkey(HotkeyAction),
    Menu(MenuItem),
    Foreground,
    OpenClip(String),
    Update(UpdateInput),
    Voice(Said),
    RetryHotkeys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Idle,
    Recording,
    Problem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuEntry {
    pub item: MenuItem,
    pub label: String,
    pub separator_before: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayView {
    pub look: Look,
    pub tooltip: String,
    pub menu: Vec<MenuEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub open: Option<String>,
}

pub trait Host {
    fn show(&mut self, view: &TrayView);
    fn register_hotkey(&mut self, action: HotkeyAction, spec: HotkeySpec) -> Result<(), String>;
    fn unregister_hotkeys(&mut self);
    fn notify(&mut self, note: &Note);
    fn play_save_sound(&mut self);
    fn open_window(&mut self, page: Page, path: Option<String>) -> Result<(), String>;
    fn close_window(&mut self);
    fn broadcast(&mut self, event: &Event);
    fn load_settings(&mut self) -> Result<Settings, String>;
    fn apply_start_with_windows(&mut self, enabled: bool) -> Result<(), String>;
    fn listen(&mut self, voice: &Voice);
    fn retry_hotkeys_in(&mut self, after: Duration);
    fn watch_gamepad(&mut self, on: bool);
    fn prepare_clip(&mut self, path: &Path);
    fn set_gaming(&mut self, gaming: bool);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Quit,
}

pub const TOOLTIP_MAX: usize = 127;
pub const HOTKEY_RETRY_FIRST: Duration = Duration::from_secs(2);
pub const HOTKEY_RETRY_MAX: Duration = Duration::from_secs(60);
