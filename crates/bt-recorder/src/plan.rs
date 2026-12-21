use std::path::Path;

use bt_audio::AudioOptions;
use bt_buffer::Store;
use bt_core::clock::Hns;
use bt_core::game::Game;
use bt_core::media::VideoCodec;
use bt_core::settings::{CaptureMode, CaptureTarget, Settings, Storage};
use bt_video::{Target, VideoOptions, VideoStats};

pub(crate) const VIDEO_TRACK: u32 = 1;
pub(crate) const FIRST_AUDIO_TRACK: u32 = 2;

const FALLBACK_SIZE: (u32, u32) = (1920, 1080);
const MIN_BUFFER_BYTES: u64 = 16 << 20;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionSpec {
    pub pid: Option<u32>,
    pub video: VideoOptions,
    pub audio: Option<AudioOptions>,
    pub seconds: u32,
    pub storage: Storage,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Want {
    pub game: Option<Game>,
    pub spec: SessionSpec,
}

pub(crate) fn want(
    settings: &Settings,
    paused: bool,
    game: Option<&Game>,
    monitor_of: impl Fn(isize) -> Option<isize>,
) -> Option<Want> {
    if paused {
        return None;
    }
    let (game, target) = match settings.capture.mode {
        CaptureMode::Off => return None,
        CaptureMode::Desktop => (None, Target::PrimaryMonitor),
        CaptureMode::Game => {
            let game = game?;
            let target = match settings.capture.target {
                CaptureTarget::Window => Target::Window(game.window),
                CaptureTarget::Monitor => {
                    monitor_of(game.window).map_or(Target::Window(game.window), Target::Monitor)
                }
            };
            (Some(game.clone()), target)
        }
    };
    let pid = game.as_ref().map(|live| live.pid);
    Some(Want {
        spec: SessionSpec {
            pid,
            video: video_options(settings, target),
            audio: audio_options(settings, pid),
            seconds: settings.buffer.seconds,
            storage: settings.buffer.storage,
        },
        game,
    })
}

pub(crate) fn video_options(settings: &Settings, target: Target) -> VideoOptions {
    VideoOptions {
        target,
        fps: settings.capture.fps,
        resolution: settings.capture.resolution,
        codec: settings.encoder.codec,
        device: settings.encoder.device,
        adapter: settings.encoder.adapter.trim().to_string(),
        quality: settings.encoder.quality,
        keyframe_interval_s: settings.encoder.keyframe_interval_s,
        capture_cursor: settings.capture.cursor,
    }
}

pub(crate) fn audio_options(settings: &Settings, game_pid: Option<u32>) -> Option<AudioOptions> {
    let audio = &settings.audio;
    let game_only = audio.output.game_only && game_pid.is_some();
    let system = audio.output.system || (audio.output.game_only && game_pid.is_none());
    if !system && !game_only && !audio.microphone && audio.extra_apps.is_empty() {
        return None;
    }
    Some(AudioOptions {
        system: system && !game_only,
        game_pid,
        game_only,
        extra_apps: bt_core::settings::normalize_extra_apps(&audio.extra_apps).unwrap_or_default(),
        microphone: audio
            .microphone
            .then(|| audio.microphone_device.trim().to_string()),
        microphone_volume: audio.microphone_volume,
        separate_tracks: audio.separate_tracks,
        bitrate_kbps: audio.bitrate_kbps,
    })
}

pub(crate) fn only_microphone_volume(
    old: Option<&AudioOptions>,
    new: Option<&AudioOptions>,
) -> Option<f32> {
    let (Some(old), Some(new)) = (old, new) else {
        return None;
    };
    let same = AudioOptions {
        microphone_volume: new.microphone_volume,
        ..old.clone()
    };
    (same == *new).then_some(new.microphone_volume)
}

pub(crate) fn audio_track_count(options: &AudioOptions) -> u32 {
    if !options.separate_tracks {
        return 1;
    }
    let output = options.system || options.game_only;
    let microphone = options.microphone.is_some();
    let extra = !options.extra_apps.is_empty();
    let count = u32::from(output) + u32::from(microphone) + u32::from(extra);
    if count > 1 { 1 + count } else { 1 }
}

pub(crate) fn keep(spec: &SessionSpec) -> Hns {
    Hns::from_secs_f64(f64::from(spec.seconds + spec.video.keyframe_interval_s))
}

pub(crate) fn store(spec: &SessionSpec, stats: &VideoStats, buffer_dir: &Path) -> Store {
    let (width, height) = match (stats.width, stats.height) {
        (0, _) | (_, 0) => spec.video.resolution.fit(FALLBACK_SIZE.0, FALLBACK_SIZE.1),
        size => size,
    };
    let video_bits = u64::from(match stats.bitrate {
        0 => {
            let efficient = !matches!(stats.codec, None | Some(VideoCodec::H264));
            spec.video
                .quality
                .bitrate(width, height, spec.video.fps, efficient)
        }
        rate => rate,
    });
    let audio_bits = spec.audio.as_ref().map_or(0, |audio| {
        u64::from(audio.bitrate_kbps) * 1000 * u64::from(audio_track_count(audio))
    });
    let seconds = u64::from(spec.seconds + spec.video.keyframe_interval_s + 2);
    let max_bytes = ((video_bits + audio_bits) * seconds / 8 * 5 / 4).max(MIN_BUFFER_BYTES);
    match spec.storage {
        Storage::Disk => Store::Disk {
            dir: buffer_dir.to_path_buf(),
            max_bytes,
        },
        Storage::Memory => Store::Memory { max_bytes },
    }
}
