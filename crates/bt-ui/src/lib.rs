mod assets;
mod auth;
mod backend;
mod real;
mod routes;
mod state;
mod util;
mod win;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use bt_core::ipc::{Command, Event, Page, Status};
use bt_core::paths::AppPaths;
use bt_core::perf::RecorderPerf;
use tokio::sync::oneshot;

pub use backend::{
    Backends, EditorApi, ExportRun, FfmpegStatus, LibraryApi, PickKind, PickRequest, SystemInfo,
};

pub use real::{media_probe, prepare_clip};
use state::AppState;

const JOB_STOP_WAIT: Duration = Duration::from_secs(5);

pub trait RecorderLink: Send + Sync + 'static {
    fn send(&self, command: Command) -> Result<(), String>;
    fn status(&self) -> Option<Status>;

    fn watch_perf(&self) {}

    fn perf(&self) -> Option<RecorderPerf> {
        None
    }
}

pub struct UiOptions {
    pub paths: AppPaths,
    pub link: Arc<dyn RecorderLink>,
}

pub struct Server {
    state: Arc<AppState>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct Pusher {
    state: Arc<AppState>,
}

impl Pusher {
    pub fn push(&self, event: &Event) {
        self.state.push_recorder(event);
    }
}

#[must_use]
pub fn page_name(page: Page) -> &'static str {
    match page {
        Page::Library => "library",
        Page::Editor => "editor",
        Page::Settings => "settings",
    }
}

impl Server {
    pub fn start(options: UiOptions) -> Result<Server, String> {
        let backends = real::backends(&options.paths)?;
        Server::start_with(options, backends)
    }

    pub fn start_with(options: UiOptions, backends: Backends) -> Result<Server, String> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
            .map_err(|err| format!("Couldn't open a local port for the window: {err}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|err| format!("Couldn't set up the window's port: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("Couldn't read the window's port: {err}"))?
            .port();
        let state = Arc::new(AppState::new(
            options.paths,
            options.link,
            backends,
            util::token()?,
            port,
        ));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(16)
            .thread_keep_alive(Duration::from_secs(10))
            .thread_name("bt-ui")
            .enable_all()
            .build()
            .map_err(|err| format!("Couldn't start the window's server: {err}"))?;
        let (shutdown, stopped) = oneshot::channel::<()>();
        let served = Arc::clone(&state);
        let thread = std::thread::Builder::new()
            .name("bt-ui-server".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let listener = match tokio::net::TcpListener::from_std(listener) {
                        Ok(tcp) => tcp,
                        Err(err) => {
                            tracing::error!("ui server couldn't use its port: {err}");
                            return;
                        }
                    };
                    let background = tokio::spawn(routes::run_background(Arc::clone(&served)));
                    let app = routes::router(served);
                    tokio::select! {
                        result = axum::serve(listener, app) => {
                            if let Err(err) = result {
                                tracing::error!("ui server stopped: {err}");
                            }
                        }
                        _ = stopped => {}
                    }
                    background.abort();
                });
                runtime.shutdown_timeout(Duration::from_millis(500));
            })
            .map_err(|err| format!("Couldn't start the window's server: {err}"))?;
        tracing::info!("ui server on 127.0.0.1:{port}");
        Ok(Server {
            state,
            shutdown: Some(shutdown),
            thread: Some(thread),
        })
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.state.port
    }

    #[must_use]
    pub fn url(&self, page: Page, path: Option<&PathBuf>) -> String {
        let mut url = format!(
            "http://127.0.0.1:{}/?t={}#/{}",
            self.state.port,
            self.state.token,
            page_name(page)
        );
        if let Some(path) = path {
            url.push_str("?path=");
            url.push_str(&util::percent_encode(&path.to_string_lossy()));
        }
        url
    }

    pub fn push(&self, event: &Event) {
        self.state.push_recorder(event);
    }

    #[must_use]
    pub fn pusher(&self) -> Pusher {
        Pusher {
            state: Arc::clone(&self.state),
        }
    }

    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        if self.shutdown.is_some() && self.state.cancel_all() > 0 {
            self.state
                .wait_idle(std::time::Instant::now() + JOB_STOP_WAIT);
        }
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.halt();
    }
}
