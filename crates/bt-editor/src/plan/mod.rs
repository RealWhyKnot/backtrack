mod build;
mod encode;
pub(crate) mod gain;
mod graph;
mod video;

use std::path::{Path, PathBuf};

use bt_num::float_to_int;
use sha2::{Digest, Sha256};

use crate::download::hex;
use crate::format::gif_output;
use crate::job::{check_output, default_output_path, partial_path};
use crate::{ExportEncoder, ExportPlan, MediaInfo, OutFormat, Overlay, Project, Span};

pub(crate) use encode::export_encoder;
use graph::Layer;
pub(crate) use video::rate_text;

pub(crate) const MAX_INLINE_GRAPH: usize = 8000;

pub(crate) fn num(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "" | "-0" => "0".into(),
        trimmed => trimmed.into(),
    }
}

fn strings<const COUNT: usize>(items: [&str; COUNT]) -> Vec<String> {
    items.iter().map(std::string::ToString::to_string).collect()
}

fn token(output: &Path) -> String {
    let digest = Sha256::digest(output.to_string_lossy().to_lowercase().as_bytes());
    hex(&digest)[..12].to_string()
}

struct WorkFiles<'dir> {
    dir: &'dir Path,
    tag: String,
    files: Vec<(PathBuf, String)>,
    temp_files: Vec<PathBuf>,
}

impl WorkFiles<'_> {
    fn pass_log(&mut self, encoder: &ExportEncoder) -> PathBuf {
        let tag = &self.tag;
        let (path, suffixes) = if encoder.name == "libx265" {
            (
                self.dir.join(format!("backtrack-{tag}.x265.log")),
                ["", ".cutree", ".temp", ".cutree.temp"],
            )
        } else {
            (
                self.dir.join(format!("backtrack-{tag}")),
                [
                    "-0.log",
                    "-0.log.mbtree",
                    "-0.log.temp",
                    "-0.log.mbtree.temp",
                ],
            )
        };
        for suffix in suffixes {
            self.temp_files
                .push(PathBuf::from(format!("{}{suffix}", path.to_string_lossy())));
        }
        path
    }

    fn palette(&mut self) -> PathBuf {
        let path = self.dir.join(format!("backtrack-{}-palette.png", self.tag));
        self.temp_files.push(path.clone());
        path
    }

    fn graph_args(&mut self, name: &str, statements: &[String]) -> Vec<String> {
        let text = statements.join(";");
        if text.len() <= MAX_INLINE_GRAPH {
            return vec!["-filter_complex".into(), text];
        }
        let path = self
            .dir
            .join(format!("backtrack-{}-{name}.graph", self.tag));
        self.files.push((path.clone(), text));
        self.temp_files.push(path.clone());
        vec![
            "-/filter_complex".into(),
            path.to_string_lossy().into_owned(),
        ]
    }
}

fn on_frames(kept: &[Span], fps: f64) -> Vec<Span> {
    let Some(base) = kept.first().map(|span| span.start) else {
        return Vec::new();
    };
    let frame = |time: f64| ((time - base) * fps).round();
    let mut done = 0.0;
    kept.iter()
        .map(|span| {
            let start = frame(span.start).max(done);
            done = frame(span.end).max(start + 1.0);
            Span {
                start: base + start / fps,
                end: base + done / fps,
            }
        })
        .collect()
}

fn input_args(
    project: &Project,
    info: &MediaInfo,
    kept: &[Span],
    layers: &[Layer],
    rate: &str,
    total: f64,
) -> Vec<String> {
    let (Some(first), Some(last)) = (kept.first(), kept.last()) else {
        return Vec::new();
    };
    let base = first.start;
    let mut inputs = Vec::new();
    if base > 0.0 {
        inputs.extend(["-ss".to_string(), num(base)]);
    }
    if base > 0.0 || info.duration <= 0.0 || (last.end - info.duration).abs() > 1e-6 {
        inputs.extend(["-t".to_string(), num(last.end - base)]);
    }
    inputs.extend([
        "-i".to_string(),
        project.source.to_string_lossy().into_owned(),
    ]);
    for layer in layers {
        inputs.extend([
            "-loop".into(),
            "1".into(),
            "-framerate".into(),
            rate.to_string(),
            "-t".into(),
            num(total),
            "-i".into(),
            layer.png.to_string_lossy().into_owned(),
        ]);
    }
    inputs
}

fn relative_spans(kept: &[Span], base: f64) -> Vec<Span> {
    kept.iter()
        .map(|span| Span {
            start: span.start - base,
            end: span.end - base,
        })
        .collect()
}

struct Setup<'plan> {
    project: &'plan Project,
    info: &'plan MediaInfo,
    overlays: &'plan [Overlay],
    kept: Vec<Span>,
    rel: Vec<Span>,
    total: f64,
    rate: String,
    input_rate: String,
    partial: PathBuf,
}

impl Setup<'_> {
    fn inputs(&self, layers: &[Layer]) -> Vec<String> {
        input_args(
            self.project,
            self.info,
            &self.kept,
            layers,
            &self.rate,
            self.total,
        )
    }
}

pub(crate) fn plan_export(
    project: &Project,
    info: &MediaInfo,
    overlays: &[Overlay],
    encoders: &[ExportEncoder],
    work_dir: &Path,
) -> Result<ExportPlan, String> {
    if let Some(problem) = project.validate(info).into_iter().next() {
        return Err(problem);
    }
    let format = project.output.format;
    if !format.is_audio() && (info.width == 0 || info.height == 0) {
        return Err("The video's size is unknown, so it can't be exported.".into());
    }
    let shaped;
    let project = if format == OutFormat::Gif {
        shaped = Project {
            output: gif_output(&project.output, project.frame_size(info).1, info.fps),
            ..project.clone()
        };
        &shaped
    } else {
        project
    };
    let (rate, output_fps) = rate_text(project.output.fps, info.fps);
    let (input_rate, fps) = if project.normal_speed() {
        (rate.clone(), output_fps)
    } else {
        rate_text(None, info.fps)
    };
    let kept = on_frames(&project.kept(info.duration), fps);
    let Some(base) = kept.first().map(|span| span.start) else {
        return Err("Nothing is left after the trim and cuts.".into());
    };
    let total = project.length_of(&kept);
    let rel = relative_spans(&kept, base);
    let encoder = export_encoder(&project.output, encoders)?;
    let output = project
        .output
        .path
        .clone()
        .unwrap_or_else(|| default_output_path(&project.source, format));
    check_output(&project.source, &output, format)?;
    let mut files = WorkFiles {
        dir: work_dir,
        tag: token(&output),
        files: Vec::new(),
        temp_files: Vec::new(),
    };
    let setup = Setup {
        project,
        info,
        overlays,
        kept,
        rel,
        total,
        rate,
        input_rate,
        partial: partial_path(&output),
    };
    let passes = match &encoder {
        Some(encoder) => build::video(&setup, encoder, &mut files)?,
        None if format == OutFormat::Gif => build::gif(&setup, &mut files)?,
        None => build::audio(&setup, &mut files)?,
    };
    Ok(ExportPlan {
        passes,
        source: project.source.clone(),
        output,
        duration: total,
        encoder,
        partial: setup.partial,
        work_files: files.files,
        temp_files: files.temp_files,
        size_limit: project
            .output
            .target_mb
            .filter(|_| format.sizes_to_target())
            .map(|mb| float_to_int::<u64, _>((mb * 1_000_000.0).floor())),
    })
}
