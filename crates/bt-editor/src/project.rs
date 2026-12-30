use std::collections::BTreeSet;

use bt_num::saturate;

use crate::{AudioRange, MediaInfo, Output, Project, Rect, Span, TextLayer};

pub(crate) const MIN_SEGMENT: f64 = 0.02;
pub(crate) const MIN_ZOOM: f64 = 0.25;
pub(crate) const MAX_VOLUME: f32 = 4.0;
const MAX_AUDIO_RANGES: usize = 500;
const EDGE: f64 = 0.05;
const RECT_SLACK: f64 = 1e-6;
const SHAPE_SLACK: f64 = 0.02;

pub(crate) fn span_len(span: &Span) -> f64 {
    span.end - span.start
}

fn rect_inside(rect: &Rect) -> bool {
    [rect.left, rect.top, rect.width, rect.height]
        .iter()
        .all(|val| val.is_finite())
        && rect.left >= -RECT_SLACK
        && rect.top >= -RECT_SLACK
        && rect.width > 0.0
        && rect.height > 0.0
        && rect.left + rect.width <= 1.0 + RECT_SLACK
        && rect.top + rect.height <= 1.0 + RECT_SLACK
}

fn text_label(layer: &TextLayer) -> String {
    let text = layer.text.trim();
    let base = if text.is_empty() {
        layer.id.trim()
    } else {
        text
    };
    let short: String = base.chars().take(24).collect();
    if short.chars().count() < base.chars().count() {
        format!("{}...", short.trim_end())
    } else {
        short
    }
}

#[derive(Default)]
struct Problems(Vec<String>);

impl Problems {
    fn add(&mut self, message: impl Into<String>) {
        let message = message.into();
        if !self.0.contains(&message) {
            self.0.push(message);
        }
    }
}

impl Project {
    #[must_use]
    pub fn trim_span(&self, duration: f64) -> Span {
        let start = self.trim.start.max(0.0);
        let end = match (self.trim.end > 0.0, duration > 0.0) {
            (true, true) => self.trim.end.min(duration),
            (true, false) => self.trim.end,
            (false, _) => duration,
        };
        Span { start, end }
    }

    #[must_use]
    pub fn kept(&self, duration: f64) -> Vec<Span> {
        let trim = self.trim_span(duration);
        let mut cuts: Vec<Span> = self
            .cuts
            .iter()
            .map(|cut| Span {
                start: cut.start.max(trim.start),
                end: cut.end.min(trim.end),
            })
            .filter(|cut| cut.end > cut.start)
            .collect();
        cuts.sort_by(|left, right| left.start.total_cmp(&right.start));
        let mut out = Vec::new();
        let mut cursor = trim.start;
        for cut in cuts {
            if cut.start > cursor {
                out.push(Span {
                    start: cursor,
                    end: cut.start,
                });
            }
            cursor = cursor.max(cut.end);
        }
        if trim.end > cursor {
            out.push(Span {
                start: cursor,
                end: trim.end,
            });
        }
        out.retain(|span| span_len(span) >= MIN_SEGMENT);
        out
    }

    #[must_use]
    pub fn output_length(&self, duration: f64) -> f64 {
        self.length_of(&self.kept(duration))
    }

    #[must_use]
    pub fn output_time(&self, duration: f64, source_time: f64) -> f64 {
        self.map_time(&self.kept(duration), source_time)
    }

    pub(crate) fn normal_speed(&self) -> bool {
        (self.speed - 1.0).abs() <= f64::EPSILON
    }

    pub(crate) fn length_of(&self, kept: &[Span]) -> f64 {
        kept.iter().map(span_len).sum::<f64>() / self.speed
    }

    pub(crate) fn map_time(&self, kept: &[Span], time: f64) -> f64 {
        let mut elapsed = 0.0;
        for span in kept {
            if time <= span.start {
                break;
            }
            elapsed += span.end.min(time) - span.start;
        }
        elapsed / self.speed
    }

    #[must_use]
    pub fn validate(&self, info: &MediaInfo) -> Vec<String> {
        let mut problems = Problems::default();
        self.check_times(info.duration, &mut problems);
        self.check_crop(info, &mut problems);
        self.check_zoom(info.duration, &mut problems);
        self.check_texts(info.duration, &mut problems);
        self.check_audio(info, &mut problems);
        self.check_fades(info.duration, &mut problems);
        check_output(&self.output, &mut problems);
        problems.0
    }

    fn check_times(&self, duration: f64, problems: &mut Problems) {
        if self.version > 1 {
            problems.add("This project was saved by a newer version of Backtrack.");
        }
        if self.source.as_os_str().is_empty() {
            problems.add("No source video is set.");
        }
        if !(0.25..=4.0).contains(&self.speed) {
            problems.add("Clip speed must be between 0.25× and 4×.");
        }
        let numbers = [self.trim.start, self.trim.end, self.fade_in, self.fade_out];
        if numbers.iter().any(|val| !val.is_finite())
            || self
                .cuts
                .iter()
                .any(|cut| !cut.start.is_finite() || !cut.end.is_finite())
        {
            problems.add("The project has a time that isn't a number.");
        }
        if self.trim.start < 0.0 {
            problems.add("The trim can't start before 0.");
        }
        if self.trim.end > 0.0 && self.trim.end <= self.trim.start {
            problems.add("The trim has to end after it starts.");
        }
        if duration > 0.0 && self.trim.start >= duration {
            problems.add("The trim starts after the video ends.");
        }
        if duration > 0.0 && self.trim.end > duration + EDGE {
            problems.add("The trim ends after the video ends.");
        }
        if self.cuts.iter().any(|cut| cut.end <= cut.start) {
            problems.add("A cut has to end after it starts.");
        }
        if self.kept(duration).is_empty() {
            problems.add("Nothing is left after the trim and cuts.");
        }
    }

    pub(crate) fn frame_size(&self, info: &MediaInfo) -> (u32, u32) {
        match self.rotation {
            90 | 270 => (info.height, info.width),
            _ => (info.width, info.height),
        }
    }

    fn check_crop(&self, info: &MediaInfo, problems: &mut Problems) {
        if !matches!(self.rotation, 0 | 90 | 180 | 270) {
            problems.add("Rotation must be a multiple of 90 degrees between 0 and 270.");
        }
        let Some(crop) = &self.crop else {
            return;
        };
        let (width, height) = self.frame_size(info);
        let sized = width > 0 && height > 0;
        if !rect_inside(crop) {
            problems.add("The crop has to be inside the frame.");
        } else if sized
            && (crop.width * f64::from(width) < 16.0 || crop.height * f64::from(height) < 16.0)
        {
            problems.add("The crop is too small.");
        } else if let (Some((num_w, den_h)), true) = (self.output.aspect, sized)
            && num_w > 0
            && den_h > 0
        {
            let crop_shape = crop.width * f64::from(width) / (crop.height * f64::from(height));
            let wanted = f64::from(num_w) / f64::from(den_h);
            if (crop_shape / wanted - 1.0).abs() > SHAPE_SLACK {
                problems.add("The crop doesn't match the output aspect ratio.");
            }
        }
    }

    fn check_zoom(&self, duration: f64, problems: &mut Problems) {
        for key in &self.zoom {
            if !key.time.is_finite()
                || key.time < 0.0
                || (duration > 0.0 && key.time > duration + EDGE)
            {
                problems.add("A zoom key is outside the video.");
            }
            if !rect_inside(&key.rect) {
                problems.add("A zoom area has to be inside the frame.");
            } else if key.rect.width < MIN_ZOOM - RECT_SLACK
                || key.rect.height < MIN_ZOOM - RECT_SLACK
            {
                problems.add("A zoom area is too small. The closest zoom is 4x.");
            } else if (key.rect.width - key.rect.height).abs() > SHAPE_SLACK {
                problems.add("A zoom area has to keep the frame's shape.");
            }
        }
    }

    fn check_texts(&self, duration: f64, problems: &mut Problems) {
        let trim = self.trim_span(duration);
        for layer in &self.texts {
            let label = text_label(layer);
            let numbers = [
                layer.start,
                layer.end,
                layer.fade_in,
                layer.fade_out,
                layer.left,
                layer.top,
            ];
            if numbers.iter().any(|val| !val.is_finite()) {
                problems.add(format!(
                    "Text \"{label}\" has a time or position that isn't a number."
                ));
                continue;
            }
            if layer.end > 0.0 && layer.end <= layer.start {
                problems.add(format!("Text \"{label}\" has to end after it starts."));
            } else {
                let end = if layer.end > 0.0 { layer.end } else { trim.end };
                if layer.start >= trim.end || end <= trim.start {
                    problems.add(format!("Text \"{label}\" is outside the trimmed part."));
                }
            }
            if layer.fade_in < 0.0 || layer.fade_out < 0.0 {
                problems.add("Fades can't be negative.");
            }
        }
    }

    #[must_use]
    pub fn has_audio_edits(&self) -> bool {
        !self.audio_ranges.is_empty()
            || self.audio.iter().any(|track| {
                track.mute || !track.volume.is_finite() || (track.volume - 1.0).abs() >= 1e-6
            })
    }

    fn check_audio(&self, info: &MediaInfo, problems: &mut Problems) {
        let mut seen = BTreeSet::new();
        for audio in &self.audio {
            let number = u64::from(audio.index) + 1;
            if saturate::<usize, _>(audio.index) >= info.audio.len() {
                problems.add(format!("Audio track {number} isn't in the file."));
            }
            if !seen.insert(audio.index) {
                problems.add(format!("Audio track {number} is listed twice."));
            }
            if !audio.volume.is_finite() || audio.volume < 0.0 || audio.volume > MAX_VOLUME {
                problems.add("Volume has to be between 0% and 400%.");
            }
        }
        if let Err(error) = AudioRange::validate_all(&self.audio_ranges, info) {
            problems.add(error);
        } else if self
            .audio_ranges
            .iter()
            .any(|range| !(seen.contains(&range.track) || (seen.is_empty() && range.track == 0)))
        {
            problems.add("An audio range refers to a missing track.");
        }
    }

    fn check_fades(&self, duration: f64, problems: &mut Problems) {
        let kept = self.kept(duration);
        let length = self.length_of(&kept);
        if self.fade_in < 0.0 || self.fade_out < 0.0 {
            problems.add("Fades can't be negative.");
        } else if !kept.is_empty() && self.fade_in + self.fade_out > length + 1e-9 {
            problems.add("The fades are longer than the clip.");
        }
    }
}

impl AudioRange {
    pub fn validate_all(ranges: &[Self], info: &MediaInfo) -> Result<(), String> {
        if ranges.len() > MAX_AUDIO_RANGES {
            return Err(format!(
                "A clip can have up to {MAX_AUDIO_RANGES} audio ranges."
            ));
        }
        let mut ranges: Vec<_> = ranges.iter().collect();
        ranges.sort_unstable_by(|left, right| {
            left.track
                .cmp(&right.track)
                .then_with(|| left.start.total_cmp(&right.start))
        });
        for range in &ranges {
            if saturate::<usize, _>(range.track) >= info.audio.len() {
                return Err("An audio range refers to a missing track.".into());
            }
            if !range.start.is_finite()
                || !range.end.is_finite()
                || range.start < 0.0
                || range.end <= range.start
                || (info.duration > 0.0 && range.end > info.duration + EDGE)
            {
                return Err("An audio range needs a start and end inside the video.".into());
            }
            if !(0.0..=1.0).contains(&range.volume) {
                return Err("An audio range needs a level between 0% and 100%.".into());
            }
            if !range.fade_down.is_finite()
                || !range.fade_up.is_finite()
                || range.fade_down < 0.0
                || range.fade_up < 0.0
                || range.fade_down + range.fade_up > range.end - range.start + 1e-9
            {
                return Err("The fades must fit inside their audio range.".into());
            }
        }
        if ranges
            .windows(2)
            .any(|pair| pair[0].track == pair[1].track && pair[1].start < pair[0].end)
        {
            return Err("Audio ranges on the same track can't overlap.".into());
        }
        Ok(())
    }
}

fn check_output(output: &Output, problems: &mut Problems) {
    if output
        .height
        .is_some_and(|height| !(16..=4320).contains(&height))
    {
        problems.add("Output height has to be between 16 and 4320.");
    }
    if output.aspect.is_some_and(|(num_w, den_h)| {
        num_w == 0 || den_h == 0 || num_w > 100 * den_h || den_h > 100 * num_w
    }) {
        problems.add("The aspect ratio has to be between 1:100 and 100:1.");
    }
    if output.fps.is_some_and(|fps| !(1..=240).contains(&fps)) {
        problems.add("Frame rate has to be between 1 and 240.");
    }
    if output
        .target_mb
        .is_some_and(|mb| !(mb.is_finite() && mb > 0.0))
    {
        problems.add("The size limit has to be above 0 MB.");
    }
}
