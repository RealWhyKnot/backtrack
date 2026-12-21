use bt_core::ipc::{RecorderState, Status, UpdateState};
use bt_core::settings::{CaptureMode, Hotkeys, Settings, parse_hotkey};

use super::{types::Look, types::MenuEntry, types::MenuItem, types::TOOLTIP_MAX, types::TrayView};
use crate::text;

#[must_use]
pub fn tray_view(status: &Status, settings: &Settings) -> TrayView {
    let game = status.game.as_ref().map(|running| running.name.as_str());
    let state_line = match status.state {
        RecorderState::Idle => match settings.capture.mode {
            CaptureMode::Off => text::TIP_OFF.to_string(),
            CaptureMode::Desktop => text::TIP_DESKTOP_WAITING.to_string(),
            CaptureMode::Game => text::TIP_WAITING.to_string(),
        },
        RecorderState::Starting => text::tip_starting(game.unwrap_or(text::THE_DESKTOP)),
        RecorderState::Recording => text::tip_recording(game, status.buffered_seconds),
        RecorderState::Paused => text::TIP_PAUSED.to_string(),
        RecorderState::Error => text::TIP_ERROR.to_string(),
    };
    let mut body = state_line;
    match status.problems.as_slice() {
        [] => {}
        [only] => {
            body.push('\n');
            body.push_str(&only.text);
        }
        many => {
            body.push('\n');
            body.push_str(&text::tip_problems(many.len()));
        }
    }
    let look =
        if status.state == RecorderState::Error || status.problems.iter().any(|prob| prob.urgent) {
            Look::Problem
        } else if status.state == RecorderState::Recording {
            Look::Recording
        } else {
            Look::Idle
        };
    TrayView {
        look,
        tooltip: tooltip(bt_core::version::VERSION, &body),
        menu: menu_entries(
            status.state == RecorderState::Paused,
            &settings.hotkeys,
            ready_version(status),
        ),
    }
}

#[must_use]
pub(super) fn tooltip(version: &str, body: &str) -> String {
    let full = format!("{}\n{body}", text::tip_title(version));
    if full.encode_utf16().count() <= TOOLTIP_MAX {
        return full;
    }
    clip_text(&format!("{}\n{body}", bt_core::APP_NAME), TOOLTIP_MAX)
}

#[must_use]
pub fn clip_text(text: &str, max_chars: usize) -> String {
    if text.encode_utf16().count() <= max_chars {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        if used + ch.len_utf16() > max_chars - 3 {
            break;
        }
        used += ch.len_utf16();
        out.push(ch);
    }
    out.truncate(out.trim_end().len());
    out.push_str("...");
    out
}

fn ready_version(status: &Status) -> Option<&str> {
    (status.update.state == UpdateState::Ready)
        .then_some(status.update.version.as_deref())
        .flatten()
}

#[must_use]
pub fn menu_entries(paused: bool, hotkeys: &Hotkeys, update: Option<&str>) -> Vec<MenuEntry> {
    let with_keys = |label: &str, keys: &str| {
        let keys = keys.trim();
        if keys.is_empty() || parse_hotkey(keys).is_err() {
            label.to_string()
        } else {
            format!("{label}\t{keys}")
        }
    };
    let mut entries = vec![
        MenuEntry {
            item: MenuItem::SaveClip,
            label: with_keys(text::MENU_SAVE_CLIP, &hotkeys.save_clip),
            separator_before: false,
        },
        MenuEntry {
            item: MenuItem::PauseResume,
            label: with_keys(
                if paused {
                    text::MENU_RESUME
                } else {
                    text::MENU_PAUSE
                },
                &hotkeys.toggle_recording,
            ),
            separator_before: false,
        },
        MenuEntry {
            item: MenuItem::OpenLibrary,
            label: with_keys(text::MENU_OPEN_LIBRARY, &hotkeys.open_library),
            separator_before: true,
        },
        MenuEntry {
            item: MenuItem::Settings,
            label: text::MENU_SETTINGS.into(),
            separator_before: false,
        },
    ];
    if let Some(version) = update {
        entries.push(MenuEntry {
            item: MenuItem::Update,
            label: text::menu_update(version),
            separator_before: true,
        });
    }
    entries.push(MenuEntry {
        item: MenuItem::Quit,
        label: text::MENU_QUIT.into(),
        separator_before: true,
    });
    entries
}
