use std::time::Duration;

use bt_core::ipc::{Problem, ProblemKey};

pub(crate) fn wait_text(wait: Duration) -> String {
    let secs = wait.as_secs();
    match secs {
        1 => "1 second".into(),
        val if val < 60 => format!("{val} seconds"),
        val if val < 120 => "1 minute".into(),
        val => format!("{} minutes", val / 60),
    }
}

fn clause(error: &str) -> &str {
    error.trim().trim_end_matches('.')
}

pub(crate) fn video_start_failed(error: &str, wait: Duration) -> Problem {
    Problem::urgent(
        ProblemKey::Recording,
        format!(
            "Couldn't start recording: {}. Trying again in {}.",
            clause(error),
            wait_text(wait)
        ),
    )
}

pub(crate) fn video_stopped(error: &str, wait: Duration) -> Problem {
    Problem::urgent(
        ProblemKey::Recording,
        format!(
            "Recording stopped: {}. Trying again in {}.",
            clause(error),
            wait_text(wait)
        ),
    )
}

pub(crate) fn buffer_failed(error: &str, wait: Duration) -> Problem {
    Problem::urgent(
        ProblemKey::Recording,
        format!(
            "Couldn't set up the replay buffer: {}. Free up disk space, or switch the buffer to memory in Settings. Trying again in {}.",
            clause(error),
            wait_text(wait)
        ),
    )
}

pub(crate) fn buffer_write_failed(error: &str, wait: Duration) -> Problem {
    Problem::urgent(
        ProblemKey::Recording,
        format!(
            "Couldn't write to the replay buffer: {}. Trying again in {}.",
            clause(error),
            wait_text(wait)
        ),
    )
}

pub(crate) fn audio_failed(error: Option<&str>, wait: Duration) -> Problem {
    let head = match error {
        Some(err) => format!("Audio recording stopped: {}.", clause(err)),
        None => "Audio recording stopped.".to_string(),
    };
    Problem::new(
        ProblemKey::Audio,
        format!(
            "{head} Video is still recording. Trying audio again in {}.",
            wait_text(wait)
        ),
    )
}

pub(crate) fn audio_start_failed(error: &str, wait: Duration) -> Problem {
    Problem::new(
        ProblemKey::Audio,
        format!(
            "Couldn't record audio: {}. Video is still recording. Trying audio again in {}.",
            clause(error),
            wait_text(wait)
        ),
    )
}

pub(crate) fn game_sound_unavailable() -> Problem {
    Problem::new(
        ProblemKey::Audio,
        "Couldn't record only the game's sound. Recording all desktop sound instead, including music and voice chat.",
    )
}

pub(crate) fn encoder_on_cpu() -> Problem {
    Problem::new(
        ProblemKey::Encoder,
        "Couldn't start the graphics card encoder. Recording with the processor instead.",
    )
}

pub(crate) fn settings_unreadable(error: &str) -> Problem {
    Problem::urgent(
        ProblemKey::Settings,
        format!(
            "Couldn't load the settings: {}. The previous settings are still in use.",
            clause(error)
        ),
    )
}

pub(crate) fn settings_repaired(fields: &[String]) -> Problem {
    Problem::urgent(
        ProblemKey::Settings,
        format!(
            "Some settings are out of range ({}), so Backtrack is using allowed values for them. Fix them in Settings.",
            fields.join(", ")
        ),
    )
}

pub(crate) fn codec_fallback(asked: &str, used: &str, hardware: bool) -> Problem {
    let text = if hardware {
        format!("The graphics card can't record {asked}. Recording {used} instead.")
    } else {
        format!("The processor encoder can't record {asked}. Recording {used} instead.")
    };
    Problem::new(ProblemKey::Encoder, text)
}

pub(crate) fn encoder_and_codec_fallback(asked: &str, used: &str) -> Problem {
    Problem::new(
        ProblemKey::Encoder,
        format!(
            "Couldn't start the graphics card encoder. Recording {used} with the processor instead of {asked}."
        ),
    )
}

pub(crate) fn settings_invalid(fields: &[String]) -> Problem {
    Problem::urgent(
        ProblemKey::Settings,
        format!(
            "Some settings are out of range ({}). The previous settings are still in use.",
            fields.join(", ")
        ),
    )
}

pub(crate) fn detection_off() -> Problem {
    Problem::new(
        ProblemKey::DetectionOff,
        "Game detection is off, so nothing is being recorded. Turn it on or switch to desktop recording in Settings.",
    )
}

pub(crate) fn recorder_not_started() -> Problem {
    Problem::urgent(
        ProblemKey::Recording,
        "Couldn't start the recorder. Restart Backtrack to try again.",
    )
}

pub(crate) fn capture_off() -> Problem {
    Problem::new(
        ProblemKey::CaptureOff,
        "Recording is off. Choose game or desktop recording in Settings.",
    )
}

pub(crate) const CAPTURE_ENDED: &str = "The screen capture ended unexpectedly.";

pub(crate) const NOTHING_TO_SAVE: &str =
    "Nothing has been recorded yet, so there's no clip to save.";

pub(crate) fn snapshot_failed(error: &str) -> String {
    format!("Couldn't read the replay buffer: {}.", clause(error))
}

pub(crate) enum FolderTrouble<'path> {
    IsFile(&'path std::path::Path),
    NotAllowed(&'path std::path::Path),
    Other(&'path std::path::Path),
}

pub(crate) fn folder_failed(trouble: &FolderTrouble<'_>) -> String {
    let reason = match trouble {
        FolderTrouble::IsFile(path) => format!("{} is a file, not a folder", path.display()),
        FolderTrouble::NotAllowed(path) => {
            format!("Backtrack isn't allowed to write to {}", path.display())
        }
        FolderTrouble::Other(path) => format!("couldn't create the folder {}", path.display()),
    };
    format!("Can't save clips: {reason}. Pick another clips folder in Settings.")
}

pub(crate) fn clips_folder(text: &str) -> Problem {
    Problem::urgent(ProblemKey::ClipsFolder, text)
}

pub(crate) const LIBRARY: &str = "library";

pub(crate) fn library_failed(path: &std::path::Path, error: &str) -> Problem {
    Problem::urgent(
        LIBRARY,
        format!(
            "Saved the clip to {}, but couldn't add it to the library: {}.",
            path.display(),
            clause(error)
        ),
    )
}

pub(crate) fn save_start_failed(error: &str) -> String {
    format!("Couldn't start saving the clip: {}.", clause(error))
}

pub(crate) const SAVE_BROKE: &str = "Couldn't save the clip because of an error in Backtrack.";

pub(crate) const CLIP_PART: &str = "clip_part";

pub(crate) fn clip_part_missing(error: &str) -> Problem {
    Problem::urgent(
        CLIP_PART,
        format!(
            "The last clip is shorter than you asked for. Couldn't read part of the replay buffer: {}.",
            clause(error)
        ),
    )
}

pub(crate) fn write_failed(path: &std::path::Path, error: &str) -> String {
    format!(
        "Couldn't save the clip to {}: {}.",
        path.display(),
        clause(error)
    )
}

pub(crate) fn window_minimized(game: &str, restore: bool) -> Problem {
    let next = if restore {
        format!(
            "Backtrack will restore it in {}.",
            wait_text(std::time::Duration::from_secs(u64::from(
                crate::core::RESTORE_AFTER_SECS
            )))
        )
    } else {
        "Restore the window to record video again.".to_string()
    };
    Problem::urgent(
        ProblemKey::Minimized,
        format!("{game}'s window is minimized, so clips only show a still picture. {next}"),
    )
}

pub(crate) fn window_restore_failed(game: &str) -> Problem {
    Problem::urgent(
        ProblemKey::Minimized,
        format!(
            "Couldn't restore {game}'s window. Clips only show a still picture until you restore it."
        ),
    )
}

pub(crate) fn set(problems: &mut Vec<Problem>, problem: Problem) {
    match problems.iter_mut().find(|prob| prob.key == problem.key) {
        Some(existing) => *existing = problem,
        None => problems.push(problem),
    }
}

pub(crate) fn clear(problems: &mut Vec<Problem>, key: ProblemKey) {
    problems.retain(|prob| !prob.is(key));
}
