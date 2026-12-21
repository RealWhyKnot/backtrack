mod backend;
mod core;
mod plan;
mod platform;
mod power;
mod problems;
mod real;
mod save;
mod status;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use bt_core::ipc::{Command, Event, RecorderState, Status};
use bt_core::paths::AppPaths;
use bt_core::settings::Settings;
use crossbeam_channel::{Receiver, Sender, bounded, select, unbounded};
use parking_lot::Mutex;

pub use backend::{
    AudioBackend, Backends, Buffer, BufferBackend, Clips, Clock, Detect, DetectBackend, LiveAudio,
    LiveVideo, Platform, Saver, VideoBackend,
};
pub use platform::SystemPlatform;
pub use power::{Away, Notice, Power, PowerAction};
#[cfg(windows)]
pub use power::{SystemNotices, decode};
pub use real::SystemClock;

use crate::core::Core;

const IDLE_WAIT: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug)]
pub struct RecorderConfig {
    pub paths: AppPaths,
    pub settings: Settings,
    pub own_exe: PathBuf,
}

enum Control {
    Command(Command),
    Suspend(Sender<()>),
    Wake,
    Shutdown,
}

pub struct Recorder {
    control: Sender<Control>,
    foreground: Sender<()>,
    status: Arc<Mutex<Status>>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    #[must_use]
    pub fn start(config: RecorderConfig, events: Sender<Event>) -> Recorder {
        let backends = Backends::real(config.paths.library_db());
        Recorder::with_backends(config, events, backends)
    }

    #[must_use]
    pub fn with_backends(
        config: RecorderConfig,
        events: Sender<Event>,
        backends: Backends,
    ) -> Recorder {
        let (control, control_rx) = unbounded();
        let (foreground, foreground_rx) = bounded(1);
        let status = Arc::new(Mutex::new(Status::default()));
        let shared = Arc::clone(&status);
        let failed = events.clone();
        let thread = std::thread::Builder::new()
            .name("bt-recorder".into())
            .spawn(move || {
                let mut core = Core::new(config, backends, events, shared);
                core.startup();
                run(&mut core, &control_rx, &foreground_rx);
                core.shutdown();
            })
            .inspect_err(|err| {
                tracing::error!("the recorder thread could not be started: {err}");
                let broken = Status {
                    state: RecorderState::Error,
                    problems: vec![problems::recorder_not_started()],
                    ..Status::default()
                };
                *status.lock() = broken.clone();
                let _ = failed.send(Event::Status { status: broken });
            })
            .ok();
        Recorder {
            control,
            foreground,
            status,
            thread,
        }
    }

    pub fn command(&self, command: Command) {
        let _ = self.control.send(Control::Command(command));
    }

    #[must_use]
    pub fn power(&self) -> Power {
        Power {
            control: self.control.clone(),
        }
    }

    pub fn foreground_changed(&self) {
        let _ = self.foreground.try_send(());
    }

    #[must_use]
    pub fn status(&self) -> Status {
        self.status.lock().clone()
    }

    pub fn shutdown(self) {
        drop(self);
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.control.send(Control::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(core: &mut Core, control: &Receiver<Control>, foreground: &Receiver<()>) {
    let saves = core.save_results();
    let exits = core.process_exits();
    loop {
        let now = core.now();
        let wait = core.deadline().map_or(IDLE_WAIT, |due| {
            Duration::from_nanos(((due.0 - now.0).max(0)).cast_unsigned() * 100)
        });
        let video = core.video_events();
        let audio = core.audio_events();
        select! {
            recv(control) -> message => match message {
                Ok(Control::Command(command)) => core.command(&command),
                Ok(Control::Suspend(done)) => {
                    core.suspend();
                    let _ = done.send(());
                }
                Ok(Control::Wake) => core.wake(),
                Ok(Control::Shutdown) | Err(_) => return,
            },
            recv(foreground) -> _ => core.foreground_changed(),
            recv(video) -> event => core.video_event(event.ok()),
            recv(audio) -> event => core.audio_event(event.ok()),
            recv(exits) -> pid => if let Ok(pid) = pid { core.process_exited(pid) },
            recv(saves) -> outcome => if let Ok(outcome) = outcome { core.save_done(outcome) },
            default(wait) => {},
        }
        core.run_due();
    }
}
