use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use bt_core::ipc::Event;
use bt_core::settings::Settings;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};

use super::Shared;
use crate::state::AppState;

struct ClientGuard(Arc<AppState>);

impl Drop for ClientGuard {
    fn drop(&mut self) {
        self.0.clients.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) async fn events(state: Shared) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let state = state.0;
    let receiver = state.events.subscribe();
    state.clients.fetch_add(1, Ordering::SeqCst);
    state.wake.notify_one();
    let guard = ClientGuard(Arc::clone(&state));
    let first: Arc<str> = Arc::from(state.status_json().to_string());
    let stream = tokio_stream::once(first)
        .chain(BroadcastStream::new(receiver).filter_map(std::result::Result::ok))
        .map(move |data| {
            let _ = &guard;
            Ok(SseEvent::default().data(data.as_ref()))
        });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

struct ScanFlag<'flag>(&'flag AtomicBool);

impl Drop for ScanFlag<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn scan_library(state: &AppState, settings: &Settings) -> bool {
    let flag = ScanFlag(&state.scanning);
    let result = state.backends.library.scan(settings);
    drop(flag);
    match result {
        Ok(report) => {
            if report.added + report.updated + report.missing + report.returned > 0 {
                state.push(&Event::LibraryChanged);
            }
            true
        }
        Err(err) => {
            tracing::warn!("library scan failed: {err}");
            false
        }
    }
}

const STATUS_EVERY: Duration = Duration::from_secs(1);
const CHECK_FOLDERS_EVERY: Duration = Duration::from_secs(10);
const SCAN_SAFETY_INTERVAL: Duration = Duration::from_secs(60);

type FolderStamps = Vec<(PathBuf, Option<SystemTime>)>;

fn folder_stamps(settings: &Settings) -> FolderStamps {
    let library = &settings.library;
    std::iter::once(library.clips_dir())
        .chain(library.watch_folders.iter().map(PathBuf::from))
        .map(|path| {
            let modified = path.metadata().and_then(|meta| meta.modified()).ok();
            (path, modified)
        })
        .collect()
}

async fn scan_changes(state: &Arc<AppState>) {
    let mut ticks = tokio::time::interval(CHECK_FOLDERS_EVERY);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut previous = FolderStamps::new();
    let mut last_scan = None;
    let mut forced = false;
    loop {
        tokio::select! {
            _ = ticks.tick() => {},
            () = state.scan_requested.notified() => forced = true,
        }
        let shared = Arc::clone(state);
        let checked = tokio::task::spawn_blocking(move || {
            let settings = shared.settings();
            let stamps = folder_stamps(&settings);
            (settings, stamps)
        })
        .await;
        let Ok((settings, stamps)) = checked else {
            continue;
        };
        let safety_scan =
            last_scan.is_none_or(|started: Instant| started.elapsed() >= SCAN_SAFETY_INTERVAL);
        if forced || stamps != previous || safety_scan {
            let shared = Arc::clone(state);
            let started = Instant::now();
            state.scanning.store(true, Ordering::SeqCst);
            let scan = tokio::task::spawn_blocking(move || scan_library(&shared, &settings));
            if scan.await.unwrap_or_default() {
                previous = stamps;
                last_scan = Some(started);
                forced = false;
            }
        }
    }
}

pub(crate) async fn run_background(state: Arc<AppState>) {
    tokio::join!(scan_changes(&state), poll_status(&state));
}

async fn poll_status(state: &Arc<AppState>) {
    let mut last = String::new();
    loop {
        if state.clients.load(Ordering::SeqCst) == 0 {
            state.wake.notified().await;
            continue;
        }
        tokio::time::sleep(STATUS_EVERY).await;
        let link = Arc::clone(state);
        let status = tokio::task::spawn_blocking(move || link.status_json().to_string())
            .await
            .unwrap_or_default();
        if !status.is_empty() && status != last {
            let _ = state.events.send(Arc::from(status.as_str()));
            last = status;
        }
    }
}
