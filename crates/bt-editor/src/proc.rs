use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bt_num::int_to_f64;

pub(crate) const CANCELED: &str = "Canceled.";
pub(crate) const TOO_LONG: &str = "ffmpeg took too long and was stopped.";
const TAIL_LINES: usize = 20;

pub(crate) const QUIET: [&str; 4] = ["-hide_banner", "-nostdin", "-loglevel", "error"];
const OVERWRITE_WITH_PROGRESS: [&str; 4] = ["-y", "-progress", "pipe:1", "-nostats"];

pub(crate) fn progress_head() -> Vec<String> {
    QUIET
        .iter()
        .chain(&OVERWRITE_WITH_PROGRESS)
        .map(std::string::ToString::to_string)
        .collect()
}

pub(crate) fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null());
    no_window(&mut cmd, false);
    cmd
}

pub(crate) fn background_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null());
    no_window(&mut cmd, true);
    cmd
}

pub(crate) fn background_threads(cores: usize) -> usize {
    (cores / 2).max(2)
}

pub(crate) fn thread_cap() -> [String; 2] {
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    ["-threads".into(), background_threads(cores).to_string()]
}

#[cfg(windows)]
fn no_window(cmd: &mut Command, background: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
    let priority = if background {
        BELOW_NORMAL_PRIORITY_CLASS
    } else {
        0
    };
    cmd.creation_flags(CREATE_NO_WINDOW | priority);
}

#[cfg(not(windows))]
fn no_window(_: &mut Command, _: bool) {}

fn tool_name(cmd: &Command) -> String {
    Path::new(cmd.get_program()).file_stem().map_or_else(
        || "ffmpeg".into(),
        |stem| stem.to_string_lossy().into_owned(),
    )
}

pub(crate) fn spawn(cmd: &mut Command) -> Result<Child, RunError> {
    let child = cmd.spawn().map_err(|error| RunError::Start {
        tool: tool_name(cmd),
        program: PathBuf::from(cmd.get_program()),
        error,
    })?;
    job::adopt(&child);
    Ok(child)
}

pub(crate) fn failure(tool: &str, stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(strip_context)
        .find(|line| !line.is_empty() && !is_chatter(line));
    match line {
        Some(line) => {
            let trimmed: String = line.chars().take(240).collect();
            format!("{tool} stopped with an error: {trimmed}")
        }
        None => format!("{tool} stopped with an error."),
    }
}

fn strip_context(line: &str) -> &str {
    let mut rest = line.trim();
    while rest.starts_with('[')
        && let Some(end) = rest.find("] ")
    {
        rest = rest[end + 2..].trim_start();
    }
    rest
}

fn is_chatter(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.starts_with("x265 [info]")
        || lower.starts_with("x265 [warning]")
        || lower.starts_with("svt[info]")
        || lower.starts_with("svt[warn]")
}

#[derive(Debug)]
pub enum RunError {
    Canceled,
    TooLong,
    Start {
        tool: String,
        program: PathBuf,
        error: std::io::Error,
    },
    Failed {
        tool: String,
        code: Option<i32>,
        stderr: String,
    },
}

impl From<RunError> for String {
    fn from(err: RunError) -> String {
        match err {
            RunError::Canceled => CANCELED.into(),
            RunError::TooLong => TOO_LONG.into(),
            RunError::Start { tool, error, .. } => format!("Couldn't start {tool}: {error}"),
            RunError::Failed { tool, stderr, .. } => failure(&tool, &stderr),
        }
    }
}

fn stderr_tail(stderr: Option<ChildStderr>) -> String {
    let mut tail = VecDeque::new();
    if let Some(err_stream) = stderr {
        for line in BufReader::new(err_stream)
            .split(b'\n')
            .map_while(Result::ok)
        {
            if tail.len() == TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(String::from_utf8_lossy(&line).trim_end().to_string());
        }
    }
    tail.into_iter().collect::<Vec<_>>().join("\n")
}

fn pump(stdout: Option<ChildStdout>, tx: &SyncSender<Vec<u8>>) {
    let Some(mut out) = stdout else {
        return;
    };
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        match out.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if tx.send(buf[..count].to_vec()).is_err() {
                    break;
                }
            }
        }
    }
}

fn reader<Output: Send + 'static>(
    name: &str,
    child: &mut Child,
    tool: &str,
    run_fn: impl FnOnce() -> Output + Send + 'static,
) -> Result<JoinHandle<Output>, RunError> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(run_fn)
        .map_err(|error| {
            let _ = child.kill();
            let _ = child.wait();
            RunError::Start {
                tool: tool.to_string(),
                program: PathBuf::from(tool),
                error,
            }
        })
}

struct Reaper(Child);

impl Drop for Reaper {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(crate) fn run(
    cmd: &mut Command,
    cancel: Option<&AtomicBool>,
    timeout: Option<Duration>,
    mut on_stdout: impl FnMut(&[u8]),
) -> Result<(), RunError> {
    let tool = tool_name(cmd);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut running = Reaper(spawn(cmd)?);
    let child = &mut running.0;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let err_thread = reader("ffmpeg-stderr", child, &tool, move || stderr_tail(stderr))?;
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(16);
    let out_thread = match reader("ffmpeg-stdout", child, &tool, move || pump(stdout, &tx)) {
        Ok(handle) => handle,
        Err(error) => {
            let _ = err_thread.join();
            return Err(error);
        }
    };
    let started = Instant::now();
    let mut stopped = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => on_stdout(&chunk),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            stopped = Some(RunError::Canceled);
        } else if timeout.is_some_and(|limit| started.elapsed() > limit) {
            stopped = Some(RunError::TooLong);
        }
        if stopped.is_some() {
            let _ = child.kill();
            break;
        }
    }
    drop(rx);
    let status = child.wait();
    let _ = out_thread.join();
    let stderr = err_thread.join().unwrap_or_default();
    if let Some(reason) = stopped {
        return Err(reason);
    }
    match status {
        Ok(exit_status) if exit_status.success() => Ok(()),
        Ok(exit_status) => Err(RunError::Failed {
            tool,
            code: exit_status.code(),
            stderr,
        }),
        Err(_) => Err(RunError::Failed {
            tool,
            code: None,
            stderr,
        }),
    }
}

pub(crate) fn output(cmd: &mut Command, timeout: Option<Duration>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    run(cmd, None, timeout, |chunk| out.extend_from_slice(chunk)).map_err(String::from)?;
    Ok(out)
}

pub(crate) struct Progress<'report> {
    duration: f64,
    pending: Vec<u8>,
    report: &'report dyn Fn(f64),
}

impl<'report> Progress<'report> {
    pub(crate) fn new(duration: f64, report: &'report dyn Fn(f64)) -> Progress<'report> {
        Progress {
            duration,
            pending: Vec::new(),
            report,
        }
    }

    pub(crate) fn feed(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        while let Some(pos) = self.pending.iter().position(|&byte| byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(at) = progress_time(line.trim()) {
                if self.duration > 0.0 {
                    (self.report)((at / self.duration).clamp(0.0, 1.0));
                }
            } else if line.trim() == "progress=end" {
                (self.report)(1.0);
            }
        }
    }
}

pub(crate) fn progress_time(line: &str) -> Option<f64> {
    let value = line
        .strip_prefix("out_time_us=")
        .or_else(|| line.strip_prefix("out_time_ms="))?;
    let us: i64 = value.trim().parse().ok()?;
    Some(int_to_f64(us.max(0)) / 1_000_000.0)
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;

    use bt_num::saturate;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows::core::PCWSTR;

    struct Job(HANDLE);

    // SAFETY: the job handle is created once, never closed, and Windows handles can be used from any thread.
    unsafe impl Send for Job {}
    // SAFETY: the job handle is only passed to AssignProcessToJobObject, which Windows allows from any thread.
    unsafe impl Sync for Job {}

    static JOB: OnceLock<Option<Job>> = OnceLock::new();

    fn create() -> Option<Job> {
        let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `info` is a fully initialised JOBOBJECT_EXTENDED_LIMIT_INFORMATION and the size passed is its own size.
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast::<core::ffi::c_void>(),
                saturate::<u32, _>(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>()),
            )
            .ok()?;
            Some(Job(job))
        }
    }

    pub(super) fn adopt(child: &Child) {
        if let Some(job) = JOB.get_or_init(create) {
            // SAFETY: the job handle lives for the process, and `child` is a running child we spawned.
            unsafe {
                let _ = AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()));
            }
        }
    }
}

#[cfg(not(windows))]
mod job {
    pub fn adopt(_: &std::process::Child) {}
}
