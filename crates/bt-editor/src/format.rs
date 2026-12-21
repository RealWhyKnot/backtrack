use std::path::Path;

use bt_core::settings::Quality;

use crate::{OutCodec, OutFormat, Output};

const GIF_LIMITS: [(u32, u32); 4] = [(10, 360), (15, 480), (20, 540), (25, 720)];

impl OutFormat {
    pub const ALL: [OutFormat; 5] = [
        OutFormat::Mp4,
        OutFormat::Webm,
        OutFormat::Gif,
        OutFormat::Mp3,
        OutFormat::Wav,
    ];

    #[must_use]
    pub fn of_path(path: &Path) -> Option<OutFormat> {
        let extension = path.extension()?.to_str()?;
        OutFormat::ALL
            .into_iter()
            .find(|format| format.matches(extension))
    }

    #[must_use]
    pub fn kind_name(self) -> &'static str {
        match self {
            OutFormat::Mp4 => "MP4 video",
            OutFormat::Webm => "WebM video",
            OutFormat::Gif => "GIF animation",
            OutFormat::Mp3 => "MP3 audio",
            OutFormat::Wav => "WAV audio",
        }
    }

    #[must_use]
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            OutFormat::Mp4 => &["mp4", "m4v", "mov"],
            OutFormat::Webm => &["webm"],
            OutFormat::Gif => &["gif"],
            OutFormat::Mp3 => &["mp3"],
            OutFormat::Wav => &["wav"],
        }
    }

    #[must_use]
    pub fn extension(self) -> &'static str {
        self.extensions()[0]
    }

    #[must_use]
    pub fn is_audio(self) -> bool {
        matches!(self, OutFormat::Mp3 | OutFormat::Wav)
    }

    #[must_use]
    pub fn video_codec(self, chosen: OutCodec) -> Option<OutCodec> {
        match self {
            OutFormat::Mp4 => Some(chosen),
            OutFormat::Webm => Some(OutCodec::Av1),
            OutFormat::Gif | OutFormat::Mp3 | OutFormat::Wav => None,
        }
    }

    #[must_use]
    pub fn sizes_to_target(self) -> bool {
        matches!(self, OutFormat::Mp4 | OutFormat::Webm)
    }

    pub(crate) fn matches(self, extension: &str) -> bool {
        self.extensions()
            .iter()
            .any(|ext| ext.eq_ignore_ascii_case(extension))
    }

    pub(crate) fn wrong_extension(self) -> String {
        let dotted: Vec<String> = self
            .extensions()
            .iter()
            .map(|ext| format!(".{ext}"))
            .collect();
        let names = match dotted.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
            _ => dotted.concat(),
        };
        format!("End the file name with {names}.")
    }
}

pub(crate) fn gif_limits(quality: Quality) -> (u32, u32) {
    match quality {
        Quality::Low => GIF_LIMITS[0],
        Quality::Medium => GIF_LIMITS[1],
        Quality::High => GIF_LIMITS[2],
        Quality::Ultra => GIF_LIMITS[3],
    }
}

pub(crate) fn gif_output(output: &Output, frame_height: u32, source_fps: f64) -> Output {
    let (max_fps, max_height) = gif_limits(output.quality);
    let fps = match output.fps {
        Some(rate) => Some(rate.min(max_fps)),
        None if source_fps > f64::from(max_fps) => Some(max_fps),
        None => None,
    };
    Output {
        fps,
        height: Some(output.height.unwrap_or(frame_height).min(max_height)),
        target_mb: None,
        ..output.clone()
    }
}

pub(crate) fn audio_args(format: OutFormat, quality: Quality, kbps: u32) -> Vec<String> {
    let pair = |codec: &str, flag: &str, value: String| {
        vec!["-c:a".to_string(), codec.into(), flag.into(), value]
    };
    match format {
        OutFormat::Mp4 => pair("aac", "-b:a", format!("{kbps}k")),
        OutFormat::Webm => pair("libopus", "-b:a", format!("{kbps}k")),
        OutFormat::Mp3 => {
            let level = match quality {
                Quality::Low => 6,
                Quality::Medium => 4,
                Quality::High => 2,
                Quality::Ultra => 0,
            };
            pair("libmp3lame", "-q:a", level.to_string())
        }
        OutFormat::Wav => vec!["-c:a".into(), "pcm_s16le".into()],
        OutFormat::Gif => Vec::new(),
    }
}

pub(crate) fn tail_args(format: OutFormat) -> Vec<String> {
    let color = [
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
    ];
    let mut args: Vec<String> = if format.video_codec(OutCodec::H264).is_some() {
        color.iter().map(ToString::to_string).collect()
    } else {
        Vec::new()
    };
    args.extend(["-map_metadata".into(), "-1".into()]);
    let muxer = match format {
        OutFormat::Mp4 => {
            args.extend(["-movflags".into(), "+faststart".into()]);
            "mp4"
        }
        OutFormat::Webm => "webm",
        OutFormat::Gif => {
            args.extend(["-loop".into(), "0".into()]);
            "gif"
        }
        OutFormat::Mp3 => "mp3",
        OutFormat::Wav => "wav",
    };
    args.extend(["-f".into(), muxer.into()]);
    args
}
