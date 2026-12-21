use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bt_core::paths::AppPaths;
use bt_core::settings::{Settings, Voice};
use bt_voice::Said;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};

use crate::text;

const TICK: Duration = Duration::from_millis(500);
const FIRST_RETRY: Duration = Duration::from_secs(2);
const LAST_RETRY: Duration = Duration::from_secs(60);
const HEALTHY_AFTER: Duration = Duration::from_secs(30);
const STOP_WAIT: Duration = Duration::from_secs(2);
const UPGRADE_TRIES: u32 = 5;
pub const LISTEN_FLAG: &str = "--listen";
const MICROPHONE_VAR: &str = "BACKTRACK_LISTEN_MICROPHONE";
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

pub type Post = Box<dyn Fn(Said) + Send + Sync>;

pub trait Ears: Send + 'static {
    fn ready(&self) -> bool;
    fn start(&mut self, microphone: &str, post: Arc<Post>) -> Result<Box<dyn Running>, String>;
    fn tick(&self) {}
}

pub trait Running: Send {
    fn exited(&mut self) -> Option<bool>;
    fn stop(self: Box<Self>);
}

pub struct Listener {
    tx: Option<Sender<Voice>>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    #[must_use]
    pub fn start(ears: Box<dyn Ears>, post: Post) -> Listener {
        let (tx, rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("voice".into())
            .stack_size(256 * 1024)
            .spawn(move || supervise(ears, &Arc::new(post), &rx))
            .map_err(|err| tracing::error!("voice thread: {err}"))
            .ok();
        Listener {
            tx: Some(tx),
            thread,
        }
    }

    pub fn set(&self, voice: &Voice) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(voice.clone());
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Live {
    run: Box<dyn Running>,
    since: Instant,
}

fn supervise(mut ears: Box<dyn Ears>, post: &Arc<Post>, rx: &Receiver<Voice>) {
    let mut want = Voice::default();
    let mut live: Option<Live> = None;
    let mut failures = 0u32;
    let mut next_try = Instant::now();
    let mut told_missing = false;
    loop {
        ears.tick();
        match rx.recv_timeout(TICK) {
            Ok(voice) => {
                let mut voice = voice;
                while let Ok(newer) = rx.try_recv() {
                    voice = newer;
                }
                if voice != want {
                    if let Some(old) = live.take() {
                        old.run.stop();
                    }
                    want = voice;
                    failures = 0;
                    told_missing = false;
                    next_try = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !want.enabled {
            continue;
        }
        if let Some(current) = &mut live
            && let Some(reported) = current.run.exited()
        {
            let lasted = current.since.elapsed();
            live = None;
            failures = if lasted >= HEALTHY_AFTER {
                1
            } else {
                failures + 1
            };
            let delay = FIRST_RETRY
                .saturating_mul(1 << (failures - 1).min(5))
                .min(LAST_RETRY);
            tracing::warn!("voice listener stopped after {lasted:?}, trying again in {delay:?}");
            next_try = Instant::now() + delay;
            if !reported {
                post(Said::Failed {
                    error: text::VOICE_STOPPED.into(),
                });
            }
        }
        if live.is_some() || Instant::now() < next_try {
            continue;
        }
        if !ears.ready() {
            if !told_missing {
                told_missing = true;
                post(Said::Failed {
                    error: text::VOICE_NOT_DOWNLOADED.into(),
                });
            }
            continue;
        }
        told_missing = false;
        match ears.start(&want.microphone_device, Arc::clone(post)) {
            Ok(run) => {
                live = Some(Live {
                    run,
                    since: Instant::now(),
                });
            }
            Err(err) => {
                failures += 1;
                next_try = Instant::now() + LAST_RETRY;
                tracing::error!("voice listener didn't start: {err}");
                post(Said::Failed {
                    error: text::voice_start_failed(&err),
                });
            }
        }
    }
    if let Some(old) = live.take() {
        old.run.stop();
    }
}

#[derive(Clone, Copy, Debug)]
struct UpgradeRetry {
    tries: u32,
    next: Instant,
}

impl UpgradeRetry {
    fn after(start: Instant) -> UpgradeRetry {
        UpgradeRetry {
            tries: 0,
            next: start + FIRST_RETRY,
        }
    }

    fn due(&mut self, now: Instant) -> bool {
        if self.tries >= UPGRADE_TRIES || now < self.next {
            return false;
        }
        self.tries += 1;
        self.next = now + FIRST_RETRY.saturating_mul(1 << self.tries);
        true
    }
}

pub struct ChildEars {
    exe: PathBuf,
    data: Option<PathBuf>,
    voice_dir: PathBuf,
    upgrade: Cell<UpgradeRetry>,
}

impl ChildEars {
    #[must_use]
    pub fn new(exe: PathBuf, data: Option<PathBuf>, paths: &AppPaths) -> ChildEars {
        ChildEars {
            exe,
            data,
            voice_dir: paths.voice_dir(),
            upgrade: Cell::new(UpgradeRetry::after(Instant::now())),
        }
    }
}

impl Ears for ChildEars {
    fn ready(&self) -> bool {
        if bt_voice::locate(&self.voice_dir).is_some() {
            return true;
        }
        let mut retry = self.upgrade.get();
        let due = retry.due(Instant::now());
        self.upgrade.set(retry);
        if due {
            bt_voice::upgrade(&self.voice_dir);
        }
        due && bt_voice::locate(&self.voice_dir).is_some()
    }

    fn start(&mut self, microphone: &str, post: Arc<Post>) -> Result<Box<dyn Running>, String> {
        let mut command = Command::new(&self.exe);
        command.arg(LISTEN_FLAG).env(MICROPHONE_VAR, microphone);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(BELOW_NORMAL_PRIORITY_CLASS);
        }
        if let Some(dir) = &self.data {
            command.arg("--data").arg(dir);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("Couldn't start the voice listener: {err}"))?;
        tracing::info!("started the voice listener {}", child.id());
        let stdout = child
            .stdout
            .take()
            .ok_or("no output from the voice listener")?;
        let reported = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&reported);
        let reader = std::thread::Builder::new()
            .name("voice-lines".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    let Some(said) = Said::from_line(&line) else {
                        continue;
                    };
                    if matches!(said, Said::Failed { .. }) {
                        seen.store(true, Ordering::SeqCst);
                    }
                    post(said);
                }
            })
            .map_err(|err| format!("Couldn't start reading the voice listener: {err}"))?;
        Ok(Box::new(ChildRun {
            stdin: child.stdin.take(),
            child,
            reader: Some(reader),
            reported,
        }))
    }
}

struct ChildRun {
    child: Child,
    stdin: Option<ChildStdin>,
    reader: Option<JoinHandle<()>>,
    reported: Arc<AtomicBool>,
}

impl ChildRun {
    fn end(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Running for ChildRun {
    fn exited(&mut self) -> Option<bool> {
        match self.child.try_wait() {
            Ok(None) => return None,
            Ok(Some(_)) => {}
            Err(err) => {
                tracing::warn!(
                    "couldn't check the voice listener {}: {err}",
                    self.child.id()
                );
            }
        }
        self.end();
        Some(self.reported.load(Ordering::SeqCst))
    }

    fn stop(mut self: Box<Self>) {
        self.stdin.take();
        let deadline = Instant::now() + STOP_WAIT;
        while Instant::now() < deadline && matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.end();
    }
}

fn microphone(given: Option<String>, paths: &AppPaths) -> Option<String> {
    let id = given.unwrap_or_else(|| {
        Settings::load(&paths.settings())
            .unwrap_or_default()
            .voice
            .microphone_device
    });
    Some(id).filter(|id| !id.is_empty())
}

pub fn run_child(paths: &AppPaths) -> i32 {
    std::thread::Builder::new()
        .name("voice-stdin".into())
        .stack_size(64 * 1024)
        .spawn(|| {
            let mut sink = [0u8; 256];
            let mut stdin = std::io::stdin();
            while matches!(stdin.read(&mut sink), Ok(read_len) if read_len > 0) {}
            bt_core::logging::flush();
            std::process::exit(0);
        })
        .ok();
    let say = |said: &Said| {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", said.line());
        let _ = out.flush();
    };
    let microphone = microphone(std::env::var(MICROPHONE_VAR).ok(), paths);
    let result = match bt_voice::locate(&paths.voice_dir()) {
        Some(pack) => bt_voice::run(&pack, microphone, &mut |said| say(said)),
        None => Err(text::VOICE_NOT_DOWNLOADED.to_string()),
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            tracing::error!("voice listener: {error}");
            say(&Said::Failed { error });
            1
        }
    }
}
