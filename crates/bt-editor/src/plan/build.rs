use super::encode::{AUDIO_KBPS, encoder_args, rate_control, two_pass};
use super::graph::{Layer, audio_graph, audio_tracks, layers, video_graph};
use super::video::{Geometry, geometry, video_filters};
use super::{Setup, WorkFiles, num, strings};
use crate::ExportEncoder;
use crate::format::{audio_args, tail_args};
use crate::proc::progress_head;

pub(crate) const NO_SOUND: &str =
    "This clip has no sound to save. Turn a track back on or pick a video format.";

fn picture(setup: &Setup<'_>, geo: &Geometry, layers: &[Layer]) -> Vec<String> {
    let project = setup.project;
    let mut chain = video_filters(project, setup.info, geo, &setup.kept);
    if !project.normal_speed() {
        chain.insert(0, format!(
            "settb=AVTB,setpts=PTS/{},fps={},tpad=stop_mode=clone:stop_duration=1,trim=duration={}",
            num(project.speed), setup.rate, num(setup.total)
        ));
    }
    video_graph(
        project,
        &setup.input_rate,
        chain,
        geo.out,
        &setup.rel,
        layers,
        setup.total,
    )
}

fn finish(mut args: Vec<String>, setup: &Setup<'_>) -> Vec<String> {
    args.extend(tail_args(setup.project.output.format));
    args.push(setup.partial.to_string_lossy().into_owned());
    args
}

pub(super) fn video(
    setup: &Setup<'_>,
    encoder: &ExportEncoder,
    files: &mut WorkFiles<'_>,
) -> Result<Vec<Vec<String>>, String> {
    let project = setup.project;
    let output = &project.output;
    let geo = geometry(project, setup.info);
    let layers = layers(project, setup.overlays, setup.info.duration, &setup.kept)?;
    let tracks = audio_tracks(project, setup.info);
    let has_audio = !tracks.is_empty();
    let (rate_ctl, audio_kbps) = rate_control(output, setup.total, has_audio)?;
    let inputs = setup.inputs(&layers);
    let video = picture(setup, &geo, &layers);
    let audio = audio_graph(project, &tracks, &setup.rel, setup.total);
    let log = two_pass(encoder, rate_ctl).then(|| files.pass_log(encoder));

    let mut passes = Vec::new();
    if let Some(log) = &log {
        let mut first = progress_head();
        first.extend(inputs.iter().cloned());
        first.extend(files.graph_args("pass1", &video));
        first.extend(strings(["-map", "[vout]", "-an"]));
        first.extend(encoder_args(encoder, rate_ctl, Some((1, log))));
        first.extend(strings(["-f", "null", "-"]));
        passes.push(first);
    }

    let mut last = progress_head();
    last.extend(inputs);
    let mut statements = video;
    statements.extend(audio);
    last.extend(files.graph_args("final", &statements));
    last.extend(strings(["-map", "[vout]"]));
    if has_audio {
        last.extend(strings(["-map", "[aout]"]));
    } else {
        last.push("-an".into());
    }
    last.extend(encoder_args(
        encoder,
        rate_ctl,
        log.as_deref().map(|path| (2, path)),
    ));
    if has_audio {
        last.extend(audio_args(output.format, output.quality, audio_kbps));
    }
    passes.push(finish(last, setup));
    Ok(passes)
}

pub(super) fn gif(
    setup: &Setup<'_>,
    files: &mut WorkFiles<'_>,
) -> Result<Vec<Vec<String>>, String> {
    let project = setup.project;
    let geo = geometry(project, setup.info);
    let layers = layers(project, setup.overlays, setup.info.duration, &setup.kept)?;
    let inputs = setup.inputs(&layers);
    let video = picture(setup, &geo, &layers);
    let palette = files.palette().to_string_lossy().into_owned();

    let mut first = progress_head();
    first.extend(inputs.iter().cloned());
    let mut scan = video.clone();
    scan.push("[vout]split[scan][seen]".into());
    scan.push("[scan]palettegen[pal]".into());
    first.extend(files.graph_args("palette", &scan));
    first.extend(strings([
        "-map",
        "[pal]",
        "-frames:v",
        "1",
        "-update",
        "1",
        "-c:v",
        "png",
        "-f",
        "image2",
    ]));
    first.push(palette.clone());
    first.extend(strings(["-map", "[seen]", "-f", "null", "-"]));

    let mut last = progress_head();
    last.extend(inputs);
    last.extend(["-i".to_string(), palette]);
    let mut draw = video;
    draw.push(format!(
        "[vout][{}:v]paletteuse=dither=sierra2_4a[gout]",
        layers.len() + 1
    ));
    last.extend(files.graph_args("final", &draw));
    last.extend(strings(["-map", "[gout]", "-an", "-c:v", "gif"]));
    Ok(vec![first, finish(last, setup)])
}

pub(super) fn audio(
    setup: &Setup<'_>,
    files: &mut WorkFiles<'_>,
) -> Result<Vec<Vec<String>>, String> {
    let project = setup.project;
    let tracks = audio_tracks(project, setup.info);
    if tracks.is_empty() {
        return Err(NO_SOUND.into());
    }
    let graph = audio_graph(project, &tracks, &setup.rel, setup.total);
    let mut pass = progress_head();
    pass.extend(setup.inputs(&[]));
    pass.extend(files.graph_args("final", &graph));
    pass.extend(strings(["-map", "[aout]", "-vn"]));
    pass.extend(audio_args(
        project.output.format,
        project.output.quality,
        AUDIO_KBPS,
    ));
    Ok(vec![finish(pass, setup)])
}
