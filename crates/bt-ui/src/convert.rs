use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bt_core::process::Hidden;
use bt_library::import::{ClipConverter, is_steam_manifest};

const POLL_INTERVAL: Duration = Duration::from_millis(100);
const CLIP_TIMEOUT: Duration = Duration::from_secs(600);
const TAIL_LINES: usize = 20;

pub(crate) struct FfmpegClipConverter {
    ffmpeg: Option<PathBuf>,
}

impl FfmpegClipConverter {
    pub(crate) fn new(ffmpeg: Option<PathBuf>) -> FfmpegClipConverter {
        FfmpegClipConverter { ffmpeg }
    }
}

impl ClipConverter for FfmpegClipConverter {
    fn available(&self) -> bool {
        self.ffmpeg.is_some()
    }

    fn convert_to_mp4(
        &self,
        source: &Path,
        dest: &Path,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        if cancel.load(Ordering::SeqCst) {
            return Err("Canceled.".into());
        }
        let exe = self
            .ffmpeg
            .as_deref()
            .ok_or_else(|| "ffmpeg isn't set up yet.".to_string())?;

        if is_steam_manifest(source) {
            return run_and_clean(steam_command(exe, source, dest), dest, cancel);
        }

        match run_checked(copy_command(exe, source, dest), cancel) {
            RunResult::Ok => return Ok(()),
            RunResult::Cancelled => {
                let _ = std::fs::remove_file(dest);
                return Err("Canceled.".into());
            }
            RunResult::TimedOut => {
                let _ = std::fs::remove_file(dest);
                return Err("ffmpeg timed out while converting the clip.".into());
            }
            RunResult::Failed(_) => {
                let _ = std::fs::remove_file(dest);
            }
        }

        run_and_clean(encode_command(exe, source, dest), dest, cancel)
    }
}

fn base_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.hidden();
    cmd.args(["-y", "-nostdin", "-hide_banner", "-loglevel", "error"]);
    cmd
}

fn steam_command(exe: &Path, source: &Path, dest: &Path) -> Command {
    let mut cmd = base_command(exe);
    cmd.args(["-protocol_whitelist", "file"])
        .arg("-i")
        .arg(source)
        .args(["-c", "copy", "-movflags", "+faststart", "-f", "mp4"])
        .arg(dest);
    cmd
}

fn copy_command(exe: &Path, source: &Path, dest: &Path) -> Command {
    let mut cmd = base_command(exe);
    cmd.arg("-i")
        .arg(source)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(dest);
    cmd
}

fn encode_command(exe: &Path, source: &Path, dest: &Path) -> Command {
    let mut cmd = base_command(exe);
    cmd.arg("-i")
        .arg(source)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "18",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ])
        .arg(dest);
    cmd
}

enum RunResult {
    Ok,
    Cancelled,
    TimedOut,
    Failed(String),
}

fn run_and_clean(cmd: Command, dest: &Path, cancel: &AtomicBool) -> Result<(), String> {
    run_and_clean_with_timeout(cmd, dest, cancel, CLIP_TIMEOUT)
}

fn run_and_clean_with_timeout(
    cmd: Command,
    dest: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<(), String> {
    match run_checked_with_timeout(cmd, cancel, timeout) {
        RunResult::Ok => Ok(()),
        RunResult::Cancelled => {
            let _ = std::fs::remove_file(dest);
            Err("Canceled.".into())
        }
        RunResult::TimedOut => {
            let _ = std::fs::remove_file(dest);
            Err("ffmpeg timed out while converting the clip.".into())
        }
        RunResult::Failed(err) => {
            let _ = std::fs::remove_file(dest);
            Err(err)
        }
    }
}

fn run_checked(cmd: Command, cancel: &AtomicBool) -> RunResult {
    run_checked_with_timeout(cmd, cancel, CLIP_TIMEOUT)
}

fn kill_child(child: &mut Child, err_thread: Option<JoinHandle<String>>) {
    let _ = child.kill();
    let _ = child.wait();
    if let Some(handle) = err_thread {
        let _ = handle.join();
    }
}

fn run_checked_with_timeout(mut cmd: Command, cancel: &AtomicBool, timeout: Duration) -> RunResult {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(proc_child) => proc_child,
        Err(err) => return RunResult::Failed(format!("Couldn't start ffmpeg: {err}")),
    };
    let stderr = child.stderr.take();
    let err_thread = std::thread::Builder::new()
        .name("bt-import-ffmpeg-stderr".into())
        .spawn(move || stderr_tail(stderr))
        .ok();

    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::SeqCst) {
            kill_child(&mut child, err_thread);
            return RunResult::Cancelled;
        }
        if Instant::now() >= deadline {
            kill_child(&mut child, err_thread);
            return RunResult::TimedOut;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let err_text = err_thread
                    .and_then(|handle| handle.join().ok())
                    .unwrap_or_default();
                if status.success() {
                    return RunResult::Ok;
                }
                let detail = err_text
                    .lines()
                    .rev()
                    .find(|line| !line.trim().is_empty())
                    .map_or("ffmpeg conversion failed.", str::trim);
                return RunResult::Failed(format!("ffmpeg couldn't convert the clip: {detail}"));
            }
            Ok(None) => std::thread::sleep(POLL_INTERVAL),
            Err(err) => {
                kill_child(&mut child, err_thread);
                return RunResult::Failed(format!("Couldn't wait for ffmpeg: {err}"));
            }
        }
    }
}

fn stderr_tail(stderr: Option<ChildStderr>) -> String {
    let mut tail = VecDeque::new();
    if let Some(err) = stderr {
        for line in BufReader::new(err).split(b'\n').map_while(Result::ok) {
            if tail.len() == TAIL_LINES {
                tail.pop_front();
            }
            tail.push_back(String::from_utf8_lossy(&line).trim_end().to_string());
        }
    }
    tail.into_iter().collect::<Vec<_>>().join("\n")
}
