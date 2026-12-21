use crate::settings::{Audio, Capture, Settings};

pub const KEYFRAME_SECONDS: (u32, u32) = (1, 10);
pub const BUFFER_SECONDS: (u32, u32) = (10, 1800);
pub const KEEP_AFTER_GAME_MAX: u32 = 600;
pub const MICROPHONE_VOLUME_MAX: f32 = 4.0;
pub const EXTRA_APPS_MAX: usize = 16;
pub const EXTRA_APP_NAME_MAX: usize = 64;

fn fix(settings: &mut Settings, field: &str) -> bool {
    match field {
        "capture.fps" => settings.capture.fps = Capture::default().fps,
        "encoder.keyframe_interval_s" => {
            let (low, high) = KEYFRAME_SECONDS;
            settings.encoder.keyframe_interval_s =
                settings.encoder.keyframe_interval_s.clamp(low, high);
        }
        "buffer.seconds" => {
            let (low, high) = BUFFER_SECONDS;
            settings.buffer.seconds = settings.buffer.seconds.clamp(low, high);
        }
        "buffer.keep_after_game_s" => {
            settings.buffer.keep_after_game_s =
                settings.buffer.keep_after_game_s.min(KEEP_AFTER_GAME_MAX);
        }
        "audio.bitrate_kbps" => settings.audio.bitrate_kbps = Audio::default().bitrate_kbps,
        "audio.extra_apps" => settings.audio.extra_apps.clear(),
        "audio.microphone_volume" => {
            let volume = settings.audio.microphone_volume;
            settings.audio.microphone_volume = if volume.is_finite() {
                volume.clamp(0.0, MICROPHONE_VOLUME_MAX)
            } else {
                Audio::default().microphone_volume
            };
        }
        "library.clips_folder" => settings.library.clips_folder.clear(),
        _ => return false,
    }
    true
}

pub fn repair_recording(settings: &mut Settings) -> Vec<String> {
    let mut fixed = Vec::new();
    for invalid in settings.validate() {
        if fix(settings, &invalid.field) {
            fixed.push(invalid.field);
        }
    }
    fixed
}
