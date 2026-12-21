use bt_core::APP_NAME;
use bt_num::float_to_int;

pub const WINDOW_TITLE: &str = APP_NAME;

pub const MENU_SAVE_CLIP: &str = "Save clip";
pub const MENU_PAUSE: &str = "Pause recording";
pub const MENU_RESUME: &str = "Resume recording";
pub const MENU_OPEN_LIBRARY: &str = "Open library";
pub const MENU_SETTINGS: &str = "Settings";
pub const MENU_QUIT: &str = "Quit";

pub const TIP_WAITING: &str = "Waiting for a game";
pub const TIP_DESKTOP_WAITING: &str = "Getting ready to record the desktop";
pub const TIP_PAUSED: &str = "Recording paused";
pub const TIP_OFF: &str = "Recording is off";
pub const TIP_ERROR: &str = "Recording stopped because of a problem";
pub const THE_DESKTOP: &str = "the desktop";

pub const NOTE_SAVED_TITLE: &str = "Clip saved";
pub const NOTE_FAILED_TITLE: &str = "Clip not saved";
pub const NOTE_OPEN_BUTTON: &str = "Open";

pub const RECORDER_NOT_RUNNING: &str =
    "Backtrack isn't running, so recording is off. Start Backtrack to record.";

pub const WEBVIEW_MISSING_AT_START: &str = "Backtrack couldn't open its graphics window, so it needs the Microsoft Edge WebView2 Runtime as a backup. \
Get it from https://developer.microsoft.com/microsoft-edge/webview2/ and then open Backtrack again.";

pub const WEBVIEW_MISSING_ON_PAGE: &str = "Backtrack couldn't draw this page on the graphics card, and the Microsoft Edge WebView2 Runtime backup isn't installed. \
Get it from https://developer.microsoft.com/microsoft-edge/webview2/ and then try again.";

#[must_use]
pub fn tip_starting(game: &str) -> String {
    format!("Starting to record {game}")
}

#[must_use]
pub fn tip_recording(game: Option<&str>, seconds: f64) -> String {
    let seconds = float_to_int::<u64, _>(seconds.max(0.0).round());
    match game {
        Some(game) => format!("Recording {game}, {seconds} s buffered"),
        None => format!("Recording the desktop, {seconds} s buffered"),
    }
}

#[must_use]
pub fn tip_problems(count: usize) -> String {
    if count == 1 {
        "1 problem. Open Settings to see it.".to_string()
    } else {
        format!("{count} problems. Open Settings to see them.")
    }
}

#[must_use]
pub fn note_saved_body(file_name: &str, game: Option<&str>, seconds: f64) -> String {
    let seconds = float_to_int::<u64, _>(seconds.max(0.0).round());
    match game {
        Some(game) => format!("{game}, {seconds} s\n{file_name}"),
        None => format!("{seconds} s\n{file_name}"),
    }
}

#[must_use]
pub fn note_minimized_title(game: &str) -> String {
    format!("{game} is minimized")
}

#[must_use]
pub fn note_minimized_body(restore_in: Option<u32>) -> String {
    let next = match restore_in {
        Some(1) => "Backtrack will restore it in 1 second.".to_string(),
        Some(seconds) => format!("Backtrack will restore it in {seconds} seconds."),
        None => "Restore the window to record video again.".to_string(),
    };
    format!("Clips only show a still picture while it's minimized. {next}")
}

#[must_use]
pub fn note_restored_title(game: &str) -> String {
    format!("Backtrack restored {game}")
}

pub const NOTE_RESTORED_BODY: &str = "The window is back behind your other windows, and clips are recording video again. \
To stop this, turn off \"Restore a minimized game window\" in Settings.";

#[must_use]
pub fn hotkey_action_name(key: &str) -> &'static str {
    match key {
        "save_clip" => "Save clip",
        "toggle_recording" => "Pause or resume",
        _ => "Open library",
    }
}

#[must_use]
pub fn hotkey_taken(action: &str, keys: &str) -> String {
    format!("{keys} for {action} is in use by another app. Pick another shortcut in Settings.")
}

#[must_use]
pub fn hotkey_duplicate(keys: &str, first: &str, second: &str) -> String {
    format!(
        "{keys} is set for both {first} and {second}. Pick another shortcut for one of them in Settings."
    )
}

#[must_use]
pub fn hotkey_invalid(action: &str, reason: &str) -> String {
    format!("The {action} shortcut doesn't work: {reason}")
}

#[must_use]
pub fn settings_broken(path: &str) -> String {
    format!(
        "{path} has a mistake, so Backtrack is using default settings. Fix or delete the file, then reload settings."
    )
}

pub const PIPE_FAILED: &str = "Backtrack couldn't open its command channel, so the editor can't reach the recorder. Restart Backtrack.";

#[must_use]
pub fn tray_failed(reason: &str) -> String {
    format!("Backtrack couldn't add its tray icon: {reason}")
}

#[must_use]
pub fn autostart_failed(reason: &str) -> String {
    format!("Couldn't change whether Backtrack starts with Windows: {reason}")
}

#[must_use]
pub fn editor_failed(reason: &str) -> String {
    format!("Couldn't open the Backtrack window: {reason}")
}

#[must_use]
pub fn ui_failed(reason: &str) -> String {
    format!("Couldn't start the Backtrack window: {reason}")
}

#[must_use]
pub fn page_failed(reason: &str) -> String {
    format!("Couldn't open this page: {reason}")
}

#[must_use]
pub fn unknown_option(option: &str) -> String {
    format!("Unknown option: {option}. Run backtrack --help to see the options.")
}

#[must_use]
pub fn option_needs_value(option: &str) -> String {
    format!("{option} needs a value. Run backtrack --help to see the options.")
}

#[must_use]
pub fn bad_page(value: &str) -> String {
    format!("{value} isn't a page. Use library, editor or settings.")
}

pub const NOT_ANSWERING: &str =
    "Backtrack didn't answer. It may be starting or closing, so try again in a moment.";

pub const SERVER_NEEDS_CONSOLE: &str = "Run backtrack --server from a terminal.";

pub const TOO_MANY_FILES: &str = "Open one file at a time.";

#[must_use]
pub fn option_not_here(option: &str, mode: &str) -> String {
    format!("{option} doesn't go with {mode}. Run backtrack --help to see the options.")
}

#[must_use]
pub fn installed(dir: &str) -> String {
    format!("Installed Backtrack in {dir} and started it.")
}

#[must_use]
pub fn installed_not_started(dir: &str, reason: &str) -> String {
    format!("Installed Backtrack in {dir}, but it didn't start: {reason}")
}

#[must_use]
pub fn uninstalled(clips: &str, data: &str) -> String {
    format!(
        "Removed Backtrack. Your clips are still in {clips} and your settings are still in {data}."
    )
}

#[must_use]
pub fn uninstalled_purged(clips: &str) -> String {
    format!("Removed Backtrack and its settings. Your clips are still in {clips}.")
}

#[must_use]
pub fn install_step_failed(what: &str, reason: &str) -> String {
    format!("Couldn't {what}: {reason}")
}

#[must_use]
pub fn still_running(seconds: u64) -> String {
    format!(
        "Backtrack is still running after {seconds} seconds. Quit it from the tray icon, then try again."
    )
}

pub const NO_LOCK_FOLDER: &str = "Backtrack couldn't find your AppData\\Local folder, so it can't check whether it's already running.";

#[must_use]
pub fn no_login_names(reason: &str) -> String {
    format!(
        "Backtrack couldn't read your Windows sign-in, so it can't check whether it's already running: {reason}"
    )
}

pub const IMPORT_NEEDS_PATH: &str = "--import needs at least one file or folder.";

pub const IMPORT_NOTHING: &str = "There are no videos to import there.";

pub const IMPORT_DRY_RUN: &str = "Dry run. Nothing was moved or copied.";

#[must_use]
pub fn import_settings_broken(path: &str) -> String {
    format!(
        "{path} has a mistake, so Backtrack can't tell where your clips folder is. Fix it, then try again."
    )
}

#[must_use]
pub fn import_library_failed(reason: &str) -> String {
    format!("Couldn't open the library: {reason}")
}

#[must_use]
pub fn import_game(game: Option<&str>) -> String {
    match game {
        Some(game) => format!("game: {game}"),
        None => "no game".to_string(),
    }
}

#[must_use]
pub fn import_planned(source: &str, dest: &str, game: Option<&str>) -> String {
    format!("{source} -> {dest} ({})", import_game(game))
}

#[must_use]
pub fn import_skipped(source: &str, reason: &str) -> String {
    format!("{source}: skipped. {reason}")
}

#[must_use]
pub fn import_failed(source: &str, error: &str) -> String {
    format!("{source}: failed. {error}")
}

#[must_use]
pub fn import_problem(source: &str, error: &str) -> String {
    format!("{source}: {error}")
}

#[must_use]
pub fn import_working(done: u32, total: u32, name: &str) -> String {
    format!("{done}/{total} {name}")
}

fn videos(count: u32) -> String {
    match count {
        1 => "1 video".to_string(),
        num => format!("{num} videos"),
    }
}

#[must_use]
pub fn import_would(copy: bool, count: u32, size: &str, dir: &str) -> String {
    let verb = if copy { "copy" } else { "move" };
    format!("Would {verb} {} ({size}) into {dir}.", videos(count))
}

#[must_use]
pub fn import_done(moved: u32, copied: u32, size: &str, dir: &str) -> String {
    match (moved, copied) {
        (0, 0) => "Nothing was imported.".to_string(),
        (moved_count, 0) => format!("Moved {} ({size}) into {dir}.", videos(moved_count)),
        (0, copied_count) => format!("Copied {} ({size}) into {dir}.", videos(copied_count)),
        (moved_count, copied_count) => format!(
            "Moved {} and copied {} ({size}) into {dir}.",
            videos(moved_count),
            videos(copied_count)
        ),
    }
}

#[must_use]
pub fn import_counts(skipped: u32, failed: u32, cancelled: u32) -> String {
    let mut parts = Vec::new();
    if skipped > 0 {
        parts.push(format!("{skipped} skipped"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if cancelled > 0 {
        parts.push(format!("{cancelled} not imported because you stopped it"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("{}.", parts.join(", "))
    }
}

#[must_use]
pub fn menu_update(version: &str) -> String {
    format!("Restart to update to {version}")
}

#[must_use]
pub fn tip_title(version: &str) -> String {
    format!("{APP_NAME} {version}")
}

pub const UPDATES_UNAVAILABLE: &str = "This copy of Backtrack can't update itself.";

#[must_use]
pub fn note_update_ready_title(version: &str) -> String {
    format!("Backtrack {version} is ready to install")
}

pub const NOTE_UPDATE_READY_BODY: &str =
    "To install it, right-click the Backtrack tray icon and choose Restart to update.";

#[must_use]
pub fn note_updated_title(version: &str) -> String {
    format!("Updated to {version}")
}

pub const NOTE_UPDATED_BODY: &str = "Backtrack is running the new version.";

pub const NOTE_NOT_UPDATED_TITLE: &str = "Backtrack didn't update";

#[must_use]
pub fn note_not_updated_body(version: &str, current: &str, log: &str) -> String {
    format!(
        "The update to {version} didn't finish, so Backtrack is still on {current}. The details are in {log}."
    )
}

#[must_use]
pub fn update_apply_failed(reason: &str) -> String {
    format!("Couldn't start the update: {reason}")
}

#[must_use]
pub fn update_check_failed(reason: &str) -> String {
    format!("Couldn't check for updates: {reason}")
}

pub const VOICE_NOT_DOWNLOADED: &str = "Voice commands are on, but speech recognition isn't downloaded yet. Get it in Settings, under Voice.";
pub const VOICE_STOPPED: &str =
    "Voice commands stopped working. Backtrack will keep trying to start them.";

#[must_use]
pub fn voice_start_failed(reason: &str) -> String {
    format!("Couldn't start voice commands: {reason}")
}

#[must_use]
pub fn help(version: &str) -> String {
    format!(
        "Backtrack {version}
Keeps the last few minutes of your game so you can save them as a clip.

Usage:
  backtrack [FILE]              Start recording in the background, or open FILE in the editor
  backtrack --editor [--page library|editor|settings] [FILE]
                                Open the Backtrack window
  backtrack --server [--page library|editor|settings]
                                Start the window's web server without a window and print its address
  backtrack --install           Install for this Windows user and start
  backtrack --uninstall         Uninstall and keep your clips and settings
  backtrack --uninstall --purge Uninstall and delete settings, keeping your clips
  backtrack --import PATH... [--copy] [--game NAME] [--dry-run]
                                Move videos from other recorders into your clips folder
  backtrack --register [--no-autostart | --keep-autostart]
                                Add the Start menu shortcut and Open with entries for this copy,
                                and start with Windows unless told not to (used by the installer)
  backtrack --unregister [--purge]
                                Remove the shortcut, Open with entries and start with Windows,
                                and with --purge delete settings too (used by the uninstaller)
  backtrack --quit              Close Backtrack if it's running
  backtrack --listen            Listen for voice commands and print what it hears
                                (Backtrack starts this itself)
  backtrack --version           Show the version
  backtrack --help              Show this help

Options:
  --data DIR                    Keep settings, the library and the buffer in DIR
  --copy                        With --import, copy the videos and leave the originals
  --game NAME                   With --import, put every video under NAME
  --dry-run                     With --import, show what would happen and change nothing
"
    )
}
