use std::path::PathBuf;
use std::process::Child;
use std::time::{Duration, Instant};

use bt_core::ipc::{Command, Page};

use crate::cli::editor_args;
use crate::instance::{Names, is_running};
use crate::pipe_client;

const FORWARD_WAIT: Duration = Duration::from_secs(5);
const STARTUP_GRACE: Duration = Duration::from_secs(15);

#[must_use]
pub fn open_command(page: Page, path: Option<String>) -> Command {
    match (page, path) {
        (_, Some(path)) => Command::OpenEditor { path },
        (Page::Settings, None) => Command::OpenSettings,
        _ => Command::OpenLibrary,
    }
}

pub struct Launcher {
    exe: PathBuf,
    data: Option<PathBuf>,
    editor_mutex: String,
    editor_pipe: String,
    starting: Option<(Instant, Child)>,
}

impl Launcher {
    #[must_use]
    pub fn new(names: &Names, exe: PathBuf, data: Option<PathBuf>) -> Launcher {
        Launcher {
            exe,
            data,
            editor_mutex: names.editor_mutex.clone(),
            editor_pipe: names.editor_pipe.clone(),
            starting: None,
        }
    }

    fn still_starting(&mut self) -> bool {
        match &mut self.starting {
            Some((at, child)) => {
                let alive = matches!(child.try_wait(), Ok(None));
                if alive && at.elapsed() < STARTUP_GRACE {
                    return true;
                }
                self.starting = None;
                false
            }
            None => false,
        }
    }

    pub fn open(&mut self, page: Page, path: Option<String>) -> Result<(), String> {
        crate::win::let_others_take_focus();
        if is_running(&self.editor_mutex) || self.still_starting() {
            let pipe = self.editor_pipe.clone();
            let command = open_command(page, path);
            std::thread::Builder::new()
                .name("open-window".into())
                .stack_size(64 * 1024)
                .spawn(move || {
                    if let Err(err) = pipe_client::send(&pipe, &command, FORWARD_WAIT) {
                        tracing::warn!("couldn't pass {command:?} to the open window: {err:?}");
                    }
                })
                .map_err(|err| {
                    format!("Couldn't start passing the request to the open window: {err}")
                })?;
            return Ok(());
        }
        let args = editor_args(page, path.as_deref(), self.data.as_ref());
        let child = std::process::Command::new(&self.exe)
            .args(args)
            .spawn()
            .map_err(|err| format!("Couldn't start the window: {err}"))?;
        tracing::info!("started the window process {}", child.id());
        self.starting = Some((Instant::now(), child));
        Ok(())
    }

    pub fn close(&mut self) {
        self.starting = None;
        if !is_running(&self.editor_mutex) {
            return;
        }
        if let Err(err) = pipe_client::send(&self.editor_pipe, &Command::Quit, FORWARD_WAIT) {
            tracing::warn!("couldn't ask the open window to close: {err:?}");
        }
    }
}
