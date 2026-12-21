use std::path::PathBuf;
use std::time::Duration;

use bt_core::ipc::{Command, Event, Problem, ProblemKey, Status};
use bt_core::paths::AppPaths;
use bt_core::settings::Settings;
use crossbeam_channel::Sender;

use crate::instance::{Claim, Names, claim, is_running};
use crate::launch::{Launcher, open_command};
use crate::listener::{ChildEars, Listener};
use crate::pipe_client;
use crate::pipe_server::PipeServer;
use crate::prep::Preparer;
use crate::shell::{Engine, Input, Shell};
use crate::text;
use crate::tray::{HostParts, Inbox, WinHost, run};

const FORWARD_WAIT: Duration = Duration::from_secs(5);

static POWER: std::sync::Mutex<Option<bt_recorder::Power>> = std::sync::Mutex::new(None);

pub fn power() -> Option<bt_recorder::Power> {
    POWER.lock().ok().and_then(|slot| slot.clone())
}

fn set_power(power: Option<bt_recorder::Power>) {
    if let Ok(mut slot) = POWER.lock() {
        *slot = power;
    }
}

pub struct RecorderEngine(bt_recorder::Recorder);

impl Engine for RecorderEngine {
    fn command(&self, command: Command) {
        self.0.command(command);
    }

    fn foreground_changed(&self) {
        self.0.foreground_changed();
    }

    fn status(&self) -> Status {
        self.0.status()
    }

    fn shutdown(self: Box<Self>) {
        self.0.shutdown();
    }
}

pub struct NullEngine;

impl Engine for NullEngine {
    fn command(&self, command: Command) {
        tracing::info!("null engine got {command:?}");
    }

    fn foreground_changed(&self) {}

    fn status(&self) -> Status {
        Status::default()
    }

    fn shutdown(self: Box<Self>) {}
}

pub struct Options {
    pub paths: AppPaths,
    pub data_override: Option<PathBuf>,
    pub names: Names,
    pub exe: PathBuf,
    pub watch_foreground: bool,
}

pub type EngineFactory = Box<dyn FnOnce(&Options, Settings, Sender<Event>) -> Box<dyn Engine>>;

pub fn real_engine() -> EngineFactory {
    Box::new(|options, settings, events| {
        let probe = crate::perf::Probe::new(events.clone(), options.paths.settings()).install();
        let backends = probe.wrap(bt_recorder::Backends::real(options.paths.library_db()));
        let config = bt_recorder::RecorderConfig {
            paths: options.paths.clone(),
            settings,
            own_exe: options.exe.clone(),
        };
        let recorder = bt_recorder::Recorder::with_backends(config, events, backends);
        set_power(Some(recorder.power()));
        Box::new(RecorderEngine(recorder))
    })
}

fn clip_preparer(paths: &AppPaths) -> Preparer {
    let paths = paths.clone();
    Preparer::start(Box::new(move |clip, cancel| {
        let settings = Settings::load(&paths.settings())?;
        bt_ui::prepare_clip(&paths, &settings, clip, cancel)
    }))
}

pub fn load_settings(paths: &AppPaths) -> (Settings, Vec<Problem>) {
    let path = paths.settings();
    match Settings::load_checked(&path) {
        Ok(loaded) => {
            let problems = match loaded.problem() {
                Some(shown) => {
                    tracing::warn!("settings: using defaults for {}", loaded.reset.join(", "));
                    vec![Problem::new(ProblemKey::Settings, shown)]
                }
                None => Vec::new(),
            };
            (loaded.settings, problems)
        }
        Err(err) => {
            tracing::error!("settings: {err}; using defaults and leaving the file alone");
            let shown = text::settings_broken(&path.display().to_string());
            (
                Settings::default(),
                vec![Problem::urgent(ProblemKey::Settings, shown)],
            )
        }
    }
}

pub fn forward(names: &Names, file: Option<PathBuf>) -> Result<(), String> {
    let command = open_command(
        if file.is_some() {
            bt_core::ipc::Page::Editor
        } else {
            bt_core::ipc::Page::Library
        },
        file.map(|path| path.display().to_string()),
    );
    crate::win::let_others_take_focus();
    pipe_client::send(&names.recorder_pipe, &command, FORWARD_WAIT)
        .map_err(|err| text::editor_failed(&err.to_string()))
}

fn start_pipe_server(
    options: &Options,
    inbox: &Inbox,
    problems: &mut Vec<Problem>,
) -> Option<PipeServer> {
    let pipe_inbox = inbox.clone();
    match PipeServer::with_requests(
        &options.names.recorder_pipe,
        Box::new(move |command| pipe_inbox.post(Input::Command(command))),
        Box::new(|request| crate::perf::request(&request)),
    ) {
        Ok(server) => Some(server),
        Err(err) => {
            tracing::error!("pipe server: {err}");
            problems.push(Problem::urgent(ProblemKey::Pipe, text::PIPE_FAILED));
            None
        }
    }
}

fn watch_foreground(options: &Options, inbox: &Inbox) -> Option<bt_detect::ForegroundWatch> {
    if !options.watch_foreground {
        return None;
    }
    let foreground_inbox = inbox.clone();
    match bt_detect::ForegroundWatch::install(Box::new(move || {
        foreground_inbox.post(Input::Foreground);
    })) {
        Ok(watch) => Some(watch),
        Err(err) => {
            tracing::warn!("foreground watch: {err}");
            None
        }
    }
}

pub fn run_recorder(
    options: &Options,
    file: Option<PathBuf>,
    make_engine: EngineFactory,
) -> Result<(), String> {
    let _instance = match claim(&options.names.recorder_mutex)? {
        Claim::First(instance) => instance,
        Claim::Taken => {
            tracing::info!("already running, passing the request on");
            return forward(&options.names, file);
        }
    };
    if let Some(old) = Names::legacy(&options.paths.data)
        .into_iter()
        .find(|legacy| is_running(&legacy.recorder_mutex))
    {
        tracing::info!(
            "an older Backtrack is running as {}, passing the request on",
            old.recorder_mutex
        );
        return forward(&old, file);
    }
    tracing::info!(
        "recorder starting, data in {}",
        options.paths.data.display()
    );
    crate::win::set_app_id(crate::install::APP_USER_MODEL_ID);
    crate::win::calm_this_thread();
    let (settings, mut problems) = load_settings(&options.paths);
    let (inbox, rx) = Inbox::new();
    let server = start_pipe_server(options, &inbox, &mut problems);
    let shortcut = crate::install_win::layout(&options.paths.data, &settings.library.clips_dir())
        .ok()
        .map(|layout| layout.shortcut());
    let launcher = Launcher::new(
        &options.names,
        options.exe.clone(),
        options.data_override.clone(),
    );
    bt_voice::clean_leftovers(&options.paths.voice_dir());
    bt_voice::upgrade(&options.paths.voice_dir());
    bt_buffer::clean_leftovers(&options.paths.buffer());
    let voice_inbox = inbox.clone();
    let listener = Listener::start(
        Box::new(ChildEars::new(
            options.exe.clone(),
            options.data_override.clone(),
            &options.paths,
        )),
        Box::new(move |said| voice_inbox.post(Input::Voice(said))),
    );
    let host = WinHost::create(HostParts {
        inbox: inbox.clone(),
        server,
        launcher,
        settings_path: options.paths.settings(),
        shortcut,
        listener: Some(listener),
        preparer: Some(clip_preparer(&options.paths)),
    })
    .map_err(|err| text::tray_failed(&err))?;
    let (events_tx, events_rx) = crossbeam_channel::unbounded::<Event>();
    let event_inbox = inbox.clone();
    let events_thread = std::thread::Builder::new()
        .name("recorder-events".into())
        .stack_size(64 * 1024)
        .spawn(move || {
            for event in events_rx {
                crate::perf::observe(&event);
                event_inbox.post(Input::Event(event));
            }
        })
        .map_err(|err| format!("Couldn't start reading recorder events: {err}"))?;
    let engine = make_engine(options, settings.clone(), events_tx);
    let _watch = watch_foreground(options, &inbox);
    let updates = crate::updater_win::WinUpdates::new(
        inbox.clone(),
        &options.paths,
        options.exe.clone(),
        options.data_override.as_deref(),
    );
    let shell = Shell::new(host, engine, settings, problems).with_updates(Box::new(updates));
    let shell = run(shell, &inbox, &rx);
    if let Some(shell) = shell {
        drop(shell.finish());
    }
    set_power(None);
    crate::perf::Probe::release();
    let _ = events_thread.join();
    tracing::info!("recorder stopped");
    Ok(())
}
