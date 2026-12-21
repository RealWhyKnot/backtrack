use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use bt_core::ipc::{Command, Event, Request};
use bt_core::win::{FOREVER, Woke, millis, wait_any};
use serde::Deserialize;
use windows::Win32::Foundation::HANDLE;

use crate::framing::{LineReader, encode};
use crate::pipe::{Listener, Read, Reader, SecurityDescriptor, Signal, Writer, split};

const MAX_CLIENTS: usize = 48;
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
const DEPARTED_READ: Duration = Duration::from_millis(100);
const REOPEN_EVERY: Duration = Duration::from_millis(250);
const FAILURE_BACKOFF_MAX: Duration = Duration::from_secs(4);
const LOG_FAILURES_EVERY: u32 = 100;

pub type CommandHandler = Box<dyn FnMut(Command) + Send>;
pub type RequestHandler = Box<dyn FnMut(Request) + Send>;
type Wait = fn(&[HANDLE], u32) -> Woke;

#[derive(Deserialize)]
#[serde(untagged)]
enum Incoming {
    Command(Command),
    Request(Request),
}

struct Handlers {
    command: CommandHandler,
    request: Option<RequestHandler>,
}

impl Handlers {
    fn feed(&mut self, lines: &mut LineReader, bytes: &[u8]) {
        for incoming in lines.feed::<Incoming>(bytes) {
            match incoming {
                Incoming::Command(command) => (self.command)(command),
                Incoming::Request(request) => {
                    if let Some(handler) = self.request.as_mut() {
                        handler(request);
                    }
                }
            }
        }
    }
}

struct Shared {
    stop: Signal,
    wake: Signal,
    outbox: Mutex<Vec<Vec<u8>>>,
    greeting: Mutex<Option<Vec<u8>>>,
}

pub struct PipeServer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl PipeServer {
    pub fn start(name: &str, on_command: CommandHandler) -> Result<PipeServer, String> {
        PipeServer::open(
            name,
            Handlers {
                command: on_command,
                request: None,
            },
        )
    }

    pub fn with_requests(
        name: &str,
        on_command: CommandHandler,
        on_request: RequestHandler,
    ) -> Result<PipeServer, String> {
        PipeServer::open(
            name,
            Handlers {
                command: on_command,
                request: Some(on_request),
            },
        )
    }

    fn open(name: &str, handlers: Handlers) -> Result<PipeServer, String> {
        PipeServer::open_with(name, handlers, wait_any, None)
    }

    fn open_with(
        name: &str,
        handlers: Handlers,
        wait: Wait,
        greeting: Option<Vec<u8>>,
    ) -> Result<PipeServer, String> {
        let security = SecurityDescriptor::current_user_only()?;
        let listener = Listener::open(name, true, &security)?;
        let shared = Arc::new(Shared {
            stop: crate::pipe::signal()?,
            wake: crate::pipe::signal()?,
            outbox: Mutex::new(Vec::new()),
            greeting: Mutex::new(greeting),
        });
        let name = name.to_string();
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("pipe".into())
            .stack_size(128 * 1024)
            .spawn(move || serve(&name, &security, listener, &worker, handlers, wait))
            .map_err(|err| format!("Couldn't start the pipe server: {err}"))?;
        Ok(PipeServer {
            shared,
            thread: Some(thread),
        })
    }

    pub fn broadcast(&self, event: &Event) {
        let line = encode(event);
        if matches!(event, Event::Status { .. }) {
            *self
                .shared
                .greeting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(line.clone());
        }
        self.shared
            .outbox
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line);
        self.shared.wake.set();
    }

    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.shared.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.halt();
    }
}

struct Client {
    reader: Reader,
    writer: Writer,
    lines: LineReader,
}

fn read_departed(reader: &mut Reader, handlers: &mut Handlers) {
    let mut lines = LineReader::new();
    while let Some(Read::Data(bytes)) = reader.wait(DEPARTED_READ) {
        if bytes.is_empty() {
            break;
        }
        handlers.feed(&mut lines, bytes);
    }
}

fn welcome(pipe: crate::pipe::Handle, shared: &Shared, handlers: &mut Handlers) -> Option<Client> {
    let (mut reader, mut writer) = split(pipe).ok()?;
    let greeting = shared
        .greeting
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some(line) = greeting
        && writer.write_all(&line, WRITE_TIMEOUT).is_err()
    {
        read_departed(&mut reader, handlers);
        return None;
    }
    if !reader.start() {
        return None;
    }
    Some(Client {
        reader,
        writer,
        lines: LineReader::new(),
    })
}

pub(crate) fn failure_backoff(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    (REOPEN_EVERY * (1 << doublings)).min(FAILURE_BACKOFF_MAX)
}

fn serve(
    name: &str,
    security: &SecurityDescriptor,
    first: Listener,
    shared: &Shared,
    mut handlers: Handlers,
    wait: Wait,
) {
    crate::win::calm_this_thread();
    let mut listener = Some(first);
    let mut clients: Vec<Client> = Vec::new();
    let mut wait_handles: Vec<HANDLE> = Vec::with_capacity(MAX_CLIENTS + 3);
    let mut failures = 0;
    let mut fresh = false;
    loop {
        if listener.is_none() {
            match Listener::open(name, fresh, security) {
                Ok(next) => {
                    listener = Some(next);
                    fresh = false;
                }
                Err(err) => tracing::warn!("pipe: can't open another instance of {name}: {err}"),
            }
        }
        if let Some(open) = listener.as_mut()
            && let Err(err) = open.listen()
        {
            tracing::warn!("pipe: can't listen on {name}: {err}");
            listener = None;
        }
        wait_handles.clear();
        wait_handles.push(shared.stop.raw());
        wait_handles.push(shared.wake.raw());
        let listening = listener.as_ref().filter(|_| clients.len() < MAX_CLIENTS);
        wait_handles.extend(listening.map(Listener::signal));
        let first_client = wait_handles.len();
        wait_handles.extend(clients.iter().map(|client| client.reader.signal()));
        let timeout = if listener.is_some() {
            FOREVER
        } else {
            millis(REOPEN_EVERY)
        };
        let index = match wait(&wait_handles, timeout) {
            Woke::Signaled(index) => index,
            Woke::TimedOut => continue,
            Woke::Failed => {
                failures += 1;
                if failures == 1 || failures % LOG_FAILURES_EVERY == 0 {
                    tracing::error!(
                        "pipe: wait failed on {name} ({failures} in a row), dropping {} clients and opening it again",
                        clients.len()
                    );
                }
                clients.clear();
                listener = None;
                fresh = true;
                if matches!(
                    wait_any(&[shared.stop.raw()], millis(failure_backoff(failures))),
                    Woke::Signaled(_)
                ) {
                    return;
                }
                continue;
            }
        };
        if failures > 0 {
            tracing::info!("pipe: {name} is working again after {failures} failed waits");
            failures = 0;
        }
        if index == 0 {
            return;
        }
        if index == 1 {
            shared.wake.reset();
            let lines = std::mem::take(
                &mut *shared
                    .outbox
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            for line in &lines {
                clients.retain_mut(|client| client.writer.write_all(line, WRITE_TIMEOUT).is_ok());
            }
            continue;
        }
        if index < first_client {
            if let Some(client) = listener.take().and_then(Listener::accept) {
                if let Some(accepted) = welcome(client, shared, &mut handlers) {
                    clients.push(accepted);
                } else {
                    tracing::debug!("pipe: a client left before it was greeted");
                }
            }
            continue;
        }
        let at = index - first_client;
        let client = &mut clients[at];
        let alive = match client.reader.finish() {
            Read::Closed => false,
            Read::Data(bytes) => {
                handlers.feed(&mut client.lines, bytes);
                client.reader.start()
            }
        };
        if !alive {
            clients.swap_remove(at);
        }
    }
}
