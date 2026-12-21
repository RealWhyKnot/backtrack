mod types;
mod view;

use std::path::Path;
use std::time::Duration;

use bt_core::ipc::{Command, Event, Page, Problem, ProblemKey, RecorderState, Status};
use bt_core::settings::{HotkeySpec, Settings, parse_hotkey};
use bt_voice::Said;

use crate::text;
use crate::updater::{Changes, NoUpdates, UpdateIo, Updater};

pub use types::{
    Engine, Flow, HOTKEY_RETRY_FIRST, HOTKEY_RETRY_MAX, Host, HotkeyAction, Input, Look, MenuEntry,
    MenuItem, Note, TOOLTIP_MAX, TrayView,
};
pub use view::{clip_text, menu_entries, tray_view};

pub struct Shell<HostImpl: Host> {
    host: HostImpl,
    engine: Box<dyn Engine>,
    settings: Settings,
    recorder: Status,
    problems: Vec<Problem>,
    shown: Option<TrayView>,
    updater: Updater,
    waiting: Vec<(HotkeyAction, HotkeySpec)>,
    retry_after: Duration,
}

impl<HostImpl: Host> Shell<HostImpl> {
    pub fn new(
        host: HostImpl,
        engine: Box<dyn Engine>,
        settings: Settings,
        problems: Vec<Problem>,
    ) -> Shell<HostImpl> {
        Shell {
            host,
            engine,
            settings,
            recorder: Status::default(),
            problems,
            shown: None,
            updater: Updater::new(Box::new(NoUpdates)),
            waiting: Vec::new(),
            retry_after: HOTKEY_RETRY_FIRST,
        }
    }

    #[must_use]
    pub fn with_updates(mut self, io: Box<dyn UpdateIo>) -> Shell<HostImpl> {
        self.updater = Updater::new(io);
        self
    }

    pub fn host(&mut self) -> &mut HostImpl {
        &mut self.host
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn status(&self) -> Status {
        let mut status = self.recorder.clone();
        for problem in &self.problems {
            if !status
                .problems
                .iter()
                .any(|existing| existing.key == problem.key)
            {
                status.problems.push(problem.clone());
            }
        }
        status.update = Box::new(self.updater.status());
        status
    }

    pub fn start(&mut self) {
        self.recorder = self.engine.status();
        self.apply_autostart();
        self.register_hotkeys();
        self.host.listen(&self.settings.voice);
        self.host.watch_gamepad(self.settings.hotkeys.gamepad_save);
        let changes = self.updater.start();
        self.apply_changes(&changes);
        self.publish();
    }

    fn busy(&self) -> bool {
        self.recorder.game.is_some()
            && matches!(
                self.recorder.state,
                RecorderState::Starting | RecorderState::Recording
            )
    }

    fn apply_changes(&mut self, changes: &Changes) -> Flow {
        for note in &changes.notes {
            self.host.notify(note);
        }
        if changes.changed || !changes.notes.is_empty() {
            self.publish();
        }
        if changes.quit {
            Flow::Quit
        } else {
            Flow::Continue
        }
    }

    pub fn set_problem(&mut self, problem: Problem) {
        self.problems.retain(|existing| existing.key != problem.key);
        self.problems.push(problem);
        self.publish();
    }

    pub fn clear_problem(&mut self, key: &str) {
        let before = self.problems.len();
        self.problems.retain(|existing| existing.key != key);
        if self.problems.len() != before {
            self.publish();
        }
    }

    pub fn finish(mut self) -> HostImpl {
        self.host.watch_gamepad(false);
        self.host.unregister_hotkeys();
        self.engine.shutdown();
        self.host
    }

    pub fn handle(&mut self, input: Input) -> Flow {
        match input {
            Input::Command(command) => return self.command(command),
            Input::Event(event) => self.event(&event),
            Input::Hotkey(HotkeyAction::SaveClip) | Input::Menu(MenuItem::SaveClip) => {
                self.engine.command(Command::SaveClip { seconds: None });
            }
            Input::Hotkey(HotkeyAction::ToggleRecording) | Input::Menu(MenuItem::PauseResume) => {
                let next = if self.recorder.state == RecorderState::Paused {
                    Command::Resume
                } else {
                    Command::Pause
                };
                self.engine.command(next);
            }
            Input::Hotkey(HotkeyAction::OpenLibrary) | Input::Menu(MenuItem::OpenLibrary) => {
                self.open(Page::Library, None);
            }
            Input::Menu(MenuItem::Settings) => self.open(Page::Settings, None),
            Input::Menu(MenuItem::Quit) => {
                self.host.close_window();
                return Flow::Quit;
            }
            Input::Foreground => self.engine.foreground_changed(),
            Input::OpenClip(path) => self.open(Page::Editor, Some(path)),
            Input::Voice(said) => self.voice(said),
            Input::RetryHotkeys => self.retry_hotkeys(),
            Input::Update(input) => {
                let busy = self.busy();
                let changes = self.updater.handle(input, busy, &self.settings.updates);
                return self.apply_changes(&changes);
            }
            Input::Menu(MenuItem::Update) => {
                let changes = self.updater.apply();
                return self.apply_changes(&changes);
            }
        }
        Flow::Continue
    }

    fn command(&mut self, command: Command) -> Flow {
        match command {
            Command::OpenLibrary => self.open(Page::Library, None),
            Command::OpenSettings => self.open(Page::Settings, None),
            Command::OpenEditor { path } => self.open(Page::Editor, Some(path)),
            Command::Quit => return Flow::Quit,
            Command::CheckForUpdates => {
                let changes = self.updater.check_now(&self.settings.updates);
                return self.apply_changes(&changes);
            }
            Command::ApplyUpdate => {
                let changes = self.updater.apply();
                return self.apply_changes(&changes);
            }
            Command::SkipUpdate { version } => {
                let changes = self.updater.skip(&version);
                return self.apply_changes(&changes);
            }
            Command::ReloadSettings => {
                self.engine.command(Command::ReloadSettings);
                self.reload_settings();
            }
            other => self.engine.command(other),
        }
        Flow::Continue
    }

    fn event(&mut self, event: &Event) {
        match &event {
            Event::Status { status } => {
                let gaming = status.game.is_some();
                if gaming != self.recorder.game.is_some() {
                    self.host.set_gaming(gaming);
                }
                self.recorder = status.clone();
                self.publish();
                return;
            }
            Event::ClipSaved {
                path,
                game,
                seconds,
            } => {
                let save_feedback = &self.settings.general.save_feedback;
                let (notify, sound, open) = (
                    save_feedback.notify_on_save,
                    save_feedback.save_sound,
                    save_feedback.open_library_after_save,
                );
                self.host.broadcast(event);
                self.host.prepare_clip(Path::new(path));
                if notify {
                    let file = Path::new(path)
                        .file_name()
                        .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
                    self.host.notify(&Note {
                        title: text::NOTE_SAVED_TITLE.into(),
                        body: text::note_saved_body(&file, game.as_deref(), *seconds),
                        open: Some(path.clone()),
                    });
                }
                if sound {
                    self.host.play_save_sound();
                }
                if open {
                    self.open(Page::Library, None);
                }
                return;
            }
            Event::WindowMinimized { game, restore_in } => {
                self.host.notify(&Note {
                    title: text::note_minimized_title(game),
                    body: text::note_minimized_body(*restore_in),
                    open: None,
                });
            }
            Event::WindowRestored { game } => {
                self.host.notify(&Note {
                    title: text::note_restored_title(game),
                    body: text::NOTE_RESTORED_BODY.into(),
                    open: None,
                });
            }
            Event::ClipFailed { error } if self.settings.general.save_feedback.notify_on_save => {
                self.host.notify(&Note {
                    title: text::NOTE_FAILED_TITLE.into(),
                    body: error.clone(),
                    open: None,
                });
            }
            _ => {}
        }
        self.host.broadcast(event);
    }

    fn voice(&mut self, said: Said) {
        if !self.settings.voice.enabled {
            return;
        }
        match said {
            Said::Ready => self.clear_problem(ProblemKey::Voice.as_str()),
            Said::Heard {
                text,
                seconds,
                order,
            } => {
                if order {
                    tracing::info!("voice command: {text}");
                    self.engine.command(Command::SaveClip { seconds });
                }
                self.host
                    .broadcast(&Event::VoiceHeard { text, saved: order });
            }
            Said::Failed { error } => self.set_problem(Problem::new(ProblemKey::Voice, error)),
        }
    }

    fn open(&mut self, page: Page, path: Option<String>) {
        if let Err(err) = self.host.open_window(page, path) {
            tracing::error!("couldn't open the window: {err}");
            self.host.notify(&Note {
                title: bt_core::APP_NAME.into(),
                body: text::editor_failed(&err),
                open: None,
            });
        }
    }

    fn reload_settings(&mut self) {
        match self.host.load_settings() {
            Ok(settings) => {
                let before = std::mem::replace(&mut self.settings, settings);
                self.updater
                    .settings_changed(&before.updates, &self.settings.updates);
                self.problems.retain(|prob| !prob.is(ProblemKey::Settings));
            }
            Err(shown) => {
                self.problems.retain(|prob| !prob.is(ProblemKey::Settings));
                self.problems
                    .push(Problem::urgent(ProblemKey::Settings, shown));
            }
        }
        self.apply_autostart();
        self.register_hotkeys();
        if !self.settings.voice.enabled {
            self.problems.retain(|prob| !prob.is(ProblemKey::Voice));
        }
        self.host.listen(&self.settings.voice);
        self.host.watch_gamepad(self.settings.hotkeys.gamepad_save);
        self.publish();
    }

    fn apply_autostart(&mut self) {
        self.problems.retain(|prob| !prob.is(ProblemKey::Autostart));
        if let Err(err) = self
            .host
            .apply_start_with_windows(self.settings.general.start_with_windows)
        {
            tracing::error!("start with windows: {err}");
            self.problems.push(Problem::new(
                ProblemKey::Autostart,
                text::autostart_failed(&err),
            ));
        }
    }

    fn register_hotkeys(&mut self) {
        self.host.unregister_hotkeys();
        self.problems.retain(|prob| !prob.is_hotkey());
        self.waiting.clear();
        self.retry_after = HOTKEY_RETRY_FIRST;
        let mut taken: Vec<(HotkeySpec, HotkeyAction)> = Vec::new();
        for action in HotkeyAction::ALL {
            let keys = action.keys(&self.settings.hotkeys).trim().to_string();
            if keys.is_empty() {
                continue;
            }
            let name = text::hotkey_action_name(action.key());
            let problem = match parse_hotkey(&keys) {
                Err(reason) => Some(text::hotkey_invalid(name, &reason)),
                Ok(spec) => match taken.iter().find(|(bound, _)| *bound == spec) {
                    Some((_, other)) => Some(text::hotkey_duplicate(
                        &keys,
                        text::hotkey_action_name(other.key()),
                        name,
                    )),
                    None => match self.host.register_hotkey(action, spec) {
                        Ok(()) => {
                            taken.push((spec, action));
                            None
                        }
                        Err(err) => {
                            tracing::warn!("hotkey {keys} for {}: {err}", action.key());
                            self.waiting.push((action, spec));
                            Some(text::hotkey_taken(name, &keys))
                        }
                    },
                },
            };
            if let Some(shown) = problem {
                self.problems
                    .push(Problem::urgent(action.problem_key(), shown));
            }
        }
        if !self.waiting.is_empty() {
            self.host.retry_hotkeys_in(self.retry_after);
        }
    }

    fn retry_hotkeys(&mut self) {
        let mut freed = false;
        for (action, spec) in std::mem::take(&mut self.waiting) {
            match self.host.register_hotkey(action, spec) {
                Ok(()) => {
                    tracing::info!(
                        "hotkey {} for {} is free now",
                        action.keys(&self.settings.hotkeys).trim(),
                        action.key()
                    );
                    let key = action.problem_key();
                    self.problems.retain(|prob| prob.key != key);
                    freed = true;
                }
                Err(_) => self.waiting.push((action, spec)),
            }
        }
        if !self.waiting.is_empty() {
            self.retry_after = (self.retry_after * 2).min(HOTKEY_RETRY_MAX);
            self.host.retry_hotkeys_in(self.retry_after);
        }
        if freed {
            self.publish();
        }
    }

    fn publish(&mut self) {
        let status = self.status();
        let view = tray_view(&status, &self.settings);
        if self.shown.as_ref() != Some(&view) {
            self.host.show(&view);
            self.shown = Some(view);
        }
        self.host.broadcast(&Event::Status { status });
    }
}
