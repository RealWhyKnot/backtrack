use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_log::NormalizeEvent;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::util::SubscriberInitExt;

const ROLL_AT: u64 = 1024 * 1024;
const KEEP: usize = 3;

static ACTIVE: OnceLock<Arc<FileLog>> = OnceLock::new();

struct FileLog {
    path: PathBuf,
    file: Mutex<Option<File>>,
    echo: bool,
}

struct FileLayer(Arc<FileLog>);

#[derive(Default)]
struct Line {
    message: String,
    fields: String,
}

impl Visit for Line {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else if !field.name().starts_with("log.") {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else if !field.name().starts_with("log.") {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}

fn open(path: &Path) -> Option<File> {
    OpenOptions::new().create(true).append(true).open(path).ok()
}

fn roll(path: &Path) {
    for index in (1..KEEP).rev() {
        let from = path.with_extension(format!("log.{index}"));
        let to = path.with_extension(format!("log.{}", index + 1));
        let _ = std::fs::rename(&from, &to);
    }
    let _ = std::fs::rename(path, path.with_extension("log.1"));
}

fn wanted(metadata: &Metadata<'_>) -> bool {
    let target = metadata.target();
    if matches!(
        target.split("::").next(),
        Some(
            "pageframe"
                | "pageframe_script"
                | "pageframe_dom"
                | "pageframe_paint"
                | "pageframe_render"
                | "wgpu"
                | "wgpu_core"
                | "wgpu_hal"
        )
    ) {
        return *metadata.level() <= Level::WARN;
    }
    *metadata.level() <= Level::INFO || target.starts_with("bt_")
}

impl FileLog {
    fn write(&self, line: &str) {
        if self.echo {
            let _ = std::io::stderr().lock().write_all(line.as_bytes());
        }
        let mut guard = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(mine) = guard
            .as_ref()
            .and_then(|file| file.metadata().ok())
            .map(|meta| meta.len())
            .filter(|&len| len > ROLL_AT)
        {
            *guard = None;
            if std::fs::metadata(&self.path).is_ok_and(|meta| meta.len() == mine) {
                roll(&self.path);
            }
        }
        if guard.is_none() {
            *guard = open(&self.path);
        }
        if let Some(file) = guard.as_mut() {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {
        if let Some(file) = self
            .file
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            let _ = file.flush();
        }
    }
}

impl<Sub: Subscriber> Layer<Sub> for FileLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, Sub>) {
        let normalized = event.normalized_metadata();
        let metadata = normalized.as_ref().unwrap_or_else(|| event.metadata());
        if !wanted(metadata) {
            return;
        }
        let mut line = Line::default();
        event.record(&mut line);
        let text = format!(
            "{} {:<5} {}: {}{}\n",
            timestamp(),
            metadata.level(),
            metadata.target(),
            line.message,
            line.fields
        );
        self.0.write(&text);
    }
}

fn timestamp() -> String {
    crate::time::log_stamp()
}

pub fn init(path: &Path, echo: bool) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let log = Arc::new(FileLog {
        path: path.to_path_buf(),
        file: Mutex::new(open(path)),
        echo,
    });
    let installed = tracing_subscriber::registry()
        .with(FileLayer(Arc::clone(&log)).with_filter(LevelFilter::DEBUG))
        .try_init();
    if installed.is_ok() {
        let _ = ACTIVE.set(log);
    }
}

pub fn flush() {
    if let Some(log) = ACTIVE.get() {
        log.flush();
    }
}
