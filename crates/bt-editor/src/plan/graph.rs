use std::fmt::Write as _;
use std::path::PathBuf;

use bt_num::saturate;

use super::gain::{SAMPLE_RATE, range_filter};
use super::{Setup, num};
use crate::project::span_len;
use crate::{MediaInfo, Overlay, Project, Span};

pub(super) const JOIN_FADE: f64 = 0.04;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Layer {
    pub png: PathBuf,
    pub start: f64,
    pub end: f64,
    pub fade_in: f64,
    pub fade_out: f64,
}

pub(super) fn layers(
    project: &Project,
    overlays: &[Overlay],
    duration: f64,
    kept: &[Span],
) -> Result<Vec<Layer>, String> {
    let trim = project.trim_span(duration);
    let mut out = Vec::new();
    for overlay in overlays {
        let Some(text) = project
            .texts
            .iter()
            .find(|layer| layer.id == overlay.layer_id)
        else {
            return Err("A text image doesn't match any text layer.".into());
        };
        let end = if text.end > 0.0 { text.end } else { trim.end };
        let start = project.map_time(kept, text.start);
        let mapped_end = project.map_time(kept, end);
        if mapped_end - start < 0.01 {
            continue;
        }
        let half = (mapped_end - start) / 2.0;
        out.push(Layer {
            png: overlay.png.clone(),
            start,
            end: mapped_end,
            fade_in: text.fade_in.clamp(0.0, half),
            fade_out: text.fade_out.clamp(0.0, half),
        });
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Track {
    pub index: u32,
    pub volume: f32,
    pub mono: bool,
}

pub(super) fn audio_tracks(project: &Project, info: &MediaInfo) -> Vec<Track> {
    let mono = |index: u32| {
        info.audio
            .get(saturate::<usize, _>(index))
            .is_some_and(|stream| stream.channels == 1)
    };
    if info.audio.is_empty() {
        return Vec::new();
    }
    if project.audio.is_empty() {
        return vec![Track {
            index: 0,
            volume: 1.0,
            mono: mono(0),
        }];
    }
    project
        .audio
        .iter()
        .filter(|track| {
            !track.mute
                && track.volume > 0.0
                && saturate::<usize, _>(track.index) < info.audio.len()
        })
        .map(|track| Track {
            index: track.index,
            volume: track.volume,
            mono: mono(track.index),
        })
        .collect()
}

fn labels(prefix: &str, count: usize) -> String {
    use std::fmt::Write as _;
    (0..count).fold(String::new(), |mut out, idx| {
        let _ = write!(out, "[{prefix}{idx}]");
        out
    })
}

fn fades(project: &Project, filter: &str, total: f64) -> Vec<String> {
    let mut out = Vec::new();
    if project.fade_in > 0.0 {
        out.push(format!("{filter}=t=in:st=0:d={}", num(project.fade_in)));
    }
    if project.fade_out > 0.0 {
        out.push(format!(
            "{filter}=t=out:st={}:d={}",
            num(total - project.fade_out),
            num(project.fade_out)
        ));
    }
    out
}

pub(super) fn video_graph(
    project: &Project,
    rate: &str,
    mut chain: Vec<String>,
    out: (u32, u32),
    rel: &[Span],
    layers: &[Layer],
    total: f64,
) -> Vec<String> {
    let mut graph = Vec::new();
    let count = rel.len();
    let cut = |span: &Span| {
        format!(
            "trim=start={}:end={},setpts=PTS-STARTPTS",
            num(span.start),
            num(span.end)
        )
    };
    if count == 1 {
        chain.insert(0, cut(&rel[0]));
        graph.push(format!("[0:v]fps={rate},{}", chain.join(",")));
    } else {
        graph.push(format!(
            "[0:v]fps={rate},split={count}{}",
            labels("vs", count)
        ));
        for (idx, span) in rel.iter().enumerate() {
            graph.push(format!("[vs{idx}]{}[vp{idx}]", cut(span)));
        }
        graph.push(format!(
            "{}concat=n={count}:v=1:a=0,{}",
            labels("vp", count),
            chain.join(",")
        ));
    }
    let mut tail = fades(project, "fade", total);
    tail.push("format=yuv420p".into());
    let last = graph.pop().unwrap_or_default();
    if layers.is_empty() {
        graph.push(format!("{last},{}[vout]", tail.join(",")));
        return graph;
    }
    graph.push(format!("{last}[vb]"));
    let current = overlay_layers(&mut graph, layers, out);
    graph.push(format!("[{current}]{}[vout]", tail.join(",")));
    graph
}

fn overlay_layers(graph: &mut Vec<String>, layers: &[Layer], (ow, oh): (u32, u32)) -> String {
    let mut current = "vb".to_string();
    for (idx, layer) in layers.iter().enumerate() {
        let input = idx + 1;
        let mut filters = vec!["format=rgba".to_string(), format!("scale={ow}:{oh}")];
        if layer.fade_in > 0.0 {
            filters.push(format!(
                "fade=t=in:st={}:d={}:alpha=1",
                num(layer.start),
                num(layer.fade_in)
            ));
        }
        if layer.fade_out > 0.0 {
            filters.push(format!(
                "fade=t=out:st={}:d={}:alpha=1",
                num(layer.end - layer.fade_out),
                num(layer.fade_out)
            ));
        }
        graph.push(format!("[{input}:v]{}[t{idx}]", filters.join(",")));
        graph.push(format!(
            "[{current}][t{idx}]overlay=0:0:enable='between(t,{},{})'[o{idx}]",
            num(layer.start),
            num(layer.end)
        ));
        current = format!("o{idx}");
    }
    current
}

const LIMITER: &str = "alimiter=limit=1:level=0:latency=1";

pub(super) fn audio_graph(setup: &Setup<'_>, tracks: &[Track]) -> Vec<String> {
    let project = setup.project;
    let total = setup.total;
    let mut graph = Vec::new();
    let fades = fades(project, "afade", total);
    let direct = tracks.len() == 1 && fades.is_empty() && project.normal_speed();
    for (track_idx, &track) in tracks.iter().enumerate() {
        let label = if direct {
            "aout".to_string()
        } else {
            format!("a{track_idx}")
        };
        audio_track(&mut graph, track_idx, track, setup, &label);
    }
    if direct || tracks.is_empty() {
        return graph;
    }
    let mut filters = Vec::new();
    if tracks.len() > 1 {
        filters.push(format!(
            "amix=inputs={}:normalize=0,{LIMITER}",
            tracks.len()
        ));
    }
    if !project.normal_speed() {
        let tempo = project.speed.clamp(0.5, 2.0);
        filters.push(format!("atempo={}", num(tempo)));
        if !(0.5..=2.0).contains(&project.speed) {
            filters.push(format!("atempo={}", num(project.speed / tempo)));
        }
        let duration = num(total);
        filters.push(format!(
            "apad=whole_dur={duration},atrim=duration={duration}"
        ));
    }
    filters.extend(fades);
    graph.push(format!(
        "{}{}[aout]",
        labels("a", tracks.len()),
        filters.join(",")
    ));
    graph
}

fn audio_track(
    graph: &mut Vec<String>,
    track_idx: usize,
    track: Track,
    setup: &Setup<'_>,
    label: &str,
) {
    let rel = &setup.rel;
    let count = rel.len();
    let upmix = if track.mono {
        "pan=stereo|c0=c0|c1=c0,"
    } else {
        ""
    };
    let mut head = format!(
        "[0:a:{}]aresample={SAMPLE_RATE}:async=1:first_pts=0,{upmix}aformat=sample_fmts=fltp:channel_layouts=stereo",
        track.index
    );
    if let Some(filter) = range_filter(&setup.project.audio_ranges, track.index, &setup.kept) {
        head.push_str(&filter);
    }
    if (track.volume - 1.0).abs() > 1e-6 {
        let _ = write!(head, ",volume={}", num(f64::from(track.volume)));
    }
    if track.volume > 1.0 {
        let _ = write!(head, ",{LIMITER}");
    }
    let cut = |span: &Span| {
        format!(
            "atrim=start={}:end={},asetpts=PTS-STARTPTS",
            num(span.start),
            num(span.end)
        )
    };
    if count == 1 {
        graph.push(format!("{head},{}[{label}]", cut(&rel[0])));
        return;
    }
    graph.push(format!(
        "{head},asplit={count}{}",
        labels(&format!("a{track_idx}s"), count)
    ));
    for (idx, span) in rel.iter().enumerate() {
        let fade = JOIN_FADE.min(span_len(span) / 2.0);
        let mut chain = cut(span);
        if idx > 0 {
            let _ = write!(chain, ",afade=t=in:st=0:d={}", num(fade));
        }
        if idx + 1 < count {
            let _ = write!(
                chain,
                ",afade=t=out:st={}:d={}",
                num(span_len(span) - fade),
                num(fade)
            );
        }
        graph.push(format!("[a{track_idx}s{idx}]{chain}[a{track_idx}p{idx}]"));
    }
    graph.push(format!(
        "{}concat=n={count}:v=0:a=1[{label}]",
        labels(&format!("a{track_idx}p"), count)
    ));
}
