use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bt_core::ipc::{Command, Event, Problem, ProblemKey, Request, Status};
use bt_core::perf::RecorderPerf;
use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};

use crate::framing::{LineReader, encode};
use crate::pipe::{ConnectError, Read, Signal, Writer, connect, split};
use crate::text;

const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const RETRY_EVERY: Duration = Duration::from_secs(2);
const PERF_FRESH: Duration = Duration::from_secs(5);

pub fn send(name: &str, command: &Command, wait_for_server: Duration) -> Result<(), ConnectError> {
    let deadline = Instant::now() + wait_for_server;
    let pipe = loop {
        match connect(name, wait_for_server) {
            Ok(pipe) => break pipe,
            Err(ConnectError::NotRunning) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(err) => return Err(err),
        }
    };
    let (_reader, mut writer) = split(pipe).map_err(ConnectError::Failed)?;
    writer
        .write_all(&encode(command), WRITE_TIMEOUT)
        .map_err(ConnectError::Failed)
}

pub type EventSink = Box<dyn Fn(Event) + Send + Sync>;

struct Shared {
    name: String,
    stop: Signal,
    writer: Mutex<Option<Writer>>,
    status: Mutex<Option<Status>>,
    perf: Mutex<Option<(Instant, RecorderPerf)>>,
    on_event: EventSink,
}

pub struct PipeLink {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PipeLink {
    pub fn start(name: &str, on_event: EventSink) -> Result<PipeLink, String> {
        let shared = Arc::new(Shared {
            name: name.to_string(),
            stop: crate::pipe::signal()?,
            writer: Mutex::new(None),
            status: Mutex::new(None),
            perf: Mutex::new(None),
            on_event,
        });
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("recorder-link".into())
            .stack_size(128 * 1024)
            .spawn(move || follow(&worker))
            .map_err(|err| format!("Couldn't start the recorder link: {err}"))?;
        Ok(PipeLink {
            shared,
            thread: Mutex::new(Some(thread)),
        })
    }

    pub fn send_command(&self, command: &Command) -> Result<(), String> {
        self.write(&encode(&command))
    }

    pub fn send_request(&self, request: &Request) -> Result<(), String> {
        self.write(&encode(request))
    }

    pub fn latest_perf(&self) -> Option<RecorderPerf> {
        self.shared
            .perf
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .filter(|(at, _)| at.elapsed() < PERF_FRESH)
            .map(|(_, perf)| perf.clone())
    }

    fn write(&self, line: &[u8]) -> Result<(), String> {
        self.shared
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
            .ok_or_else(|| text::RECORDER_NOT_RUNNING.to_string())?
            .write_all(line, WRITE_TIMEOUT)
            .map_err(|err| {
                tracing::warn!("recorder link: write failed: {err}");
                text::RECORDER_NOT_RUNNING.to_string()
            })
    }

    pub fn current_status(&self) -> Option<Status> {
        self.shared
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn stop(&self) {
        self.shared.stop.set();
        if let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = thread.join();
        }
    }
}

impl Drop for PipeLink {
    fn drop(&mut self) {
        self.stop();
    }
}

impl bt_ui::RecorderLink for PipeLink {
    fn send(&self, command: Command) -> Result<(), String> {
        self.send_command(&command)
    }

    fn status(&self) -> Option<Status> {
        self.current_status()
    }

    fn watch_perf(&self) {
        if let Err(err) = self.send_request(&Request::WatchPerf) {
            tracing::debug!("recorder link: {err}");
        }
    }

    fn perf(&self) -> Option<RecorderPerf> {
        self.latest_perf()
    }
}

#[must_use]
pub fn not_running_status() -> Status {
    Status {
        problems: vec![Problem::new(
            ProblemKey::Recorder,
            text::RECORDER_NOT_RUNNING,
        )],
        ..Status::default()
    }
}

fn follow(shared: &Shared) {
    loop {
        match connect(&shared.name, Duration::from_secs(2)) {
            Ok(pipe) => {
                let Ok((mut reader, writer)) = split(pipe) else {
                    return;
                };
                *shared
                    .writer
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(writer);
                tracing::info!("recorder link: connected");
                let stopped = listen(shared, &mut reader);
                *shared
                    .writer
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                *shared
                    .status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                *shared
                    .perf
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                if stopped {
                    return;
                }
                tracing::info!("recorder link: disconnected");
                (shared.on_event)(Event::Status {
                    status: not_running_status(),
                });
            }
            Err(ConnectError::NotRunning) => {}
            Err(ConnectError::Failed(err)) => tracing::debug!("recorder link: {err}"),
        }
        if shared.stop.wait(RETRY_EVERY) {
            return;
        }
    }
}

fn listen(shared: &Shared, reader: &mut crate::pipe::Reader) -> bool {
    let mut lines = LineReader::new();
    loop {
        if !reader.start() {
            return false;
        }
        let handles = [shared.stop.raw(), reader.signal()];
        // SAFETY: every handle in `handles` is owned by this client and open for the whole wait.
        let woke = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        if woke.0 != WAIT_OBJECT_0.0 + 1 {
            return true;
        }
        let bytes = match reader.finish() {
            Read::Closed => return false,
            Read::Data(bytes) => bytes,
        };
        for event in lines.feed::<Event>(bytes) {
            if let Event::Perf { perf } = event {
                *shared
                    .perf
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    Some((Instant::now(), *perf));
                continue;
            }
            if let Event::Status { status } = &event {
                *shared
                    .status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(status.clone());
            }
            (shared.on_event)(event);
        }
    }
}
