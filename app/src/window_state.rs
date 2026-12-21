use std::path::Path;
use std::time::{Duration, Instant};

use bt_num::saturate;
use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "window.json";
pub const DEFAULT_WIDTH: f64 = 1280.0;
pub const DEFAULT_HEIGHT: f64 = 800.0;
pub const MIN_WIDTH: f64 = 800.0;
pub const MIN_HEIGHT: f64 = 500.0;
const MIN_VISIBLE_WIDTH: i64 = 200;
const MIN_VISIBLE_HEIGHT: i64 = 100;
pub const SAVE_AFTER: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    #[serde(rename = "x")]
    pub left: i32,
    #[serde(rename = "y")]
    pub top: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub maximized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

fn overlap(a_start: i32, a_len: u32, b_start: i32, b_len: u32) -> i64 {
    let start = saturate::<i64, _>(a_start).max(saturate::<i64, _>(b_start));
    let end = (saturate::<i64, _>(a_start) + saturate::<i64, _>(a_len))
        .min(saturate::<i64, _>(b_start) + saturate::<i64, _>(b_len));
    (end - start).max(0)
}

#[must_use]
pub fn place(saved: WindowState, monitors: &[Area]) -> Option<WindowState> {
    if saved.width == 0 || saved.height == 0 {
        return None;
    }
    let host = monitors.iter().max_by_key(|area| {
        overlap(saved.left, saved.width, area.left, area.width)
            * overlap(saved.top, saved.height, area.top, area.height)
    })?;
    let visible_w = overlap(saved.left, saved.width, host.left, host.width);
    let visible_h = overlap(saved.top, saved.height, host.top, host.height);
    if visible_w < MIN_VISIBLE_WIDTH.min(saturate::<i64, _>(saved.width))
        || visible_h < MIN_VISIBLE_HEIGHT.min(saturate::<i64, _>(saved.height))
    {
        return None;
    }
    let width = saved.width.min(host.width);
    let height = saved.height.min(host.height);
    let max_x =
        saturate::<i64, _>(host.left) + saturate::<i64, _>(host.width) - saturate::<i64, _>(width);
    let max_y =
        saturate::<i64, _>(host.top) + saturate::<i64, _>(host.height) - saturate::<i64, _>(height);
    Some(WindowState {
        left: saturate::<i32, _>(i64::from(saved.left).clamp(i64::from(host.left), max_x)),
        top: saturate::<i32, _>(i64::from(saved.top).clamp(i64::from(host.top), max_y)),
        width,
        height,
        maximized: saved.maximized,
    })
}

#[derive(Debug, Default)]
pub struct SaveLater {
    at: Option<Instant>,
}

impl SaveLater {
    pub fn touch(&mut self, now: Instant) {
        self.at = Some(now + SAVE_AFTER);
    }

    pub fn due(&mut self, now: Instant) -> bool {
        match self.at {
            Some(at) if now >= at => {
                self.at = None;
                true
            }
            _ => false,
        }
    }

    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.at
    }
}

pub fn load(dir: &Path) -> Option<WindowState> {
    let text = std::fs::read_to_string(dir.join(FILE_NAME)).ok()?;
    match serde_json::from_str(&text) {
        Ok(state) => Some(state),
        Err(err) => {
            tracing::warn!("ignoring {FILE_NAME}: {err}");
            None
        }
    }
}

pub fn save(dir: &Path, state: &WindowState) {
    let result = serde_json::to_string_pretty(state)
        .map_err(|err| format!("Couldn't encode the window state: {err}"))
        .and_then(|text| {
            let path = dir.join(FILE_NAME);
            let temp = dir.join(format!("{FILE_NAME}.tmp"));
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("Couldn't create {}: {err}", dir.display()))?;
            std::fs::write(&temp, text)
                .map_err(|err| format!("Couldn't write {}: {err}", temp.display()))?;
            std::fs::rename(&temp, &path)
                .map_err(|err| format!("Couldn't replace {}: {err}", path.display()))
        });
    if let Err(err) = result {
        tracing::warn!("couldn't save the window position: {err}");
    }
}
