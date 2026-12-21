use bt_num::float_to_int;

use super::num;
use crate::{Ease, MediaInfo, Project, Rect, Span};

const SAME: f64 = 1e-9;

pub(crate) fn rate_text(fps: Option<u32>, source: f64) -> (String, f64) {
    if let Some(rate) = fps {
        return (rate.to_string(), f64::from(rate));
    }
    if !(source.is_finite() && (1.0..=1000.0).contains(&source)) {
        return ("30".into(), 30.0);
    }
    for base_rate in [24u32, 30, 48, 60, 120, 240] {
        let ntsc = f64::from(base_rate) * 1000.0 / 1001.0;
        if (source - ntsc).abs() < 0.005 {
            return (format!("{}/1001", base_rate * 1000), ntsc);
        }
    }
    if (source - source.round()).abs() < 0.01 {
        return (num(source.round()), source.round());
    }
    let rounded = (source * 1000.0).round() / 1000.0;
    (num(rounded), rounded)
}

fn even(val: f64) -> u32 {
    float_to_int::<u32, _>(((val / 2.0).round() * 2.0).max(2.0))
}

fn even_pos(val: f64) -> u32 {
    float_to_int::<u32, _>(((val / 2.0).round() * 2.0).max(0.0))
}

fn is_full(rect: &Rect) -> bool {
    rect.left.abs() < SAME
        && rect.top.abs() < SAME
        && (rect.width - 1.0).abs() < SAME
        && (rect.height - 1.0).abs() < SAME
}

fn same_rect(left: &Rect, right: &Rect) -> bool {
    (left.left - right.left).abs() < SAME
        && (left.top - right.top).abs() < SAME
        && (left.width - right.width).abs() < SAME
        && (left.height - right.height).abs() < SAME
}

pub(super) fn pixel_crop(rect: &Rect, width: u32, height: u32) -> (u32, u32, u32, u32) {
    let max_w = (width - width % 2).max(2);
    let max_h = (height - height % 2).max(2);
    let crop_w = even(rect.width * f64::from(width)).min(max_w);
    let crop_h = even(rect.height * f64::from(height)).min(max_h);
    let crop_x = even_pos(rect.left * f64::from(width)).min(width.saturating_sub(crop_w));
    let crop_y = even_pos(rect.top * f64::from(height)).min(height.saturating_sub(crop_h));
    (crop_w, crop_h, crop_x, crop_y)
}

fn compose(outer: &Rect, inner: &Rect) -> Rect {
    Rect {
        left: outer.left + inner.left * outer.width,
        top: outer.top + inner.top * outer.height,
        width: outer.width * inner.width,
        height: outer.height * inner.height,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Geometry {
    pub crop: Option<(u32, u32, u32, u32)>,
    pub cropped: (u32, u32),
    pub content: (u32, u32),
    pub out: (u32, u32),
    pub pad: Option<(u32, u32)>,
}

pub(super) fn geometry(project: &Project, info: &MediaInfo) -> Geometry {
    let (width, height) = project.frame_size(info);
    let (width, height) = (width.max(2), height.max(2));
    let crop = project
        .crop
        .filter(|rect| !is_full(rect))
        .map(|rect| pixel_crop(&rect, width, height));
    let cropped = crop.map_or((width, height), |rect| (rect.0, rect.1));
    let out_h = even(project.output.height.map_or(f64::from(height), f64::from));
    let shape = match project.output.aspect {
        Some((num_w, den_h)) if num_w > 0 && den_h > 0 => f64::from(num_w) / f64::from(den_h),
        _ => f64::from(cropped.0) / f64::from(cropped.1),
    };
    let out_w = even(f64::from(out_h) * shape);
    let source_shape = f64::from(width) / f64::from(height);
    let letterbox = crop.is_none()
        && project.output.aspect.is_some()
        && (shape / source_shape - 1.0).abs() > 0.01;
    if !letterbox {
        return Geometry {
            crop,
            cropped,
            content: (out_w, out_h),
            out: (out_w, out_h),
            pad: None,
        };
    }
    let content = if source_shape > f64::from(out_w) / f64::from(out_h) {
        (out_w, even(f64::from(out_w) / source_shape).min(out_h))
    } else {
        (even(f64::from(out_h) * source_shape).min(out_w), out_h)
    };
    let pad = (
        even_pos(f64::from(out_w - content.0) / 2.0).min(out_w - content.0),
        even_pos(f64::from(out_h - content.1) / 2.0).min(out_h - content.1),
    );
    Geometry {
        crop,
        cropped,
        content,
        out: (out_w, out_h),
        pad: Some(pad),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomPoint {
    pub(crate) time: f64,
    pub(crate) rect: Rect,
    pub(crate) ease: Ease,
}

pub(crate) fn zoom_points(project: &Project, kept: &[Span]) -> Vec<ZoomPoint> {
    let mut keys = project.zoom.clone();
    keys.sort_by(|left, right| left.time.total_cmp(&right.time));
    let mut out: Vec<ZoomPoint> = Vec::new();
    for key in keys {
        let point = ZoomPoint {
            time: project.map_time(kept, key.time),
            rect: key.rect,
            ease: key.ease,
        };
        match out.last_mut() {
            Some(last) if (point.time - last.time).abs() < 1e-6 => *last = point,
            _ => out.push(point),
        }
    }
    out
}

pub(crate) fn zoom_expr(points: &[ZoomPoint], pick: fn(&Rect) -> f64) -> String {
    let count = points.len();
    if count == 0 {
        return "0".into();
    }
    let mut expr = num(pick(&points[count - 1].rect));
    for idx in (0..count - 1).rev() {
        let (prev, next) = (&points[idx], &points[idx + 1]);
        let (va, vb) = (pick(&prev.rect), pick(&next.rect));
        let frac = format!("((t-{})/{})", num(prev.time), num(next.time - prev.time));
        let seg = if (vb - va).abs() < SAME || prev.ease == Ease::Hold {
            num(va)
        } else {
            match prev.ease {
                Ease::Linear => format!("{}+({})*{frac}", num(va), num(vb - va)),
                _ => format!("{}+({})*{frac}*{frac}*(3-2*{frac})", num(va), num(vb - va)),
            }
        };
        expr = format!("if(lt(t,{}),{seg},{expr})", num(next.time));
    }
    format!(
        "if(lt(t,{}),{},{expr})",
        num(points[0].time),
        num(pick(&points[0].rect))
    )
}

enum Zoom {
    None,
    Static(Rect),
    Moving(Vec<ZoomPoint>),
}

fn zoom_mode(points: Vec<ZoomPoint>) -> Zoom {
    match points.first() {
        None => Zoom::None,
        Some(first)
            if points
                .iter()
                .all(|point| same_rect(&point.rect, &first.rect)) =>
        {
            if is_full(&first.rect) {
                Zoom::None
            } else {
                Zoom::Static(first.rect)
            }
        }
        Some(_) => Zoom::Moving(points),
    }
}

pub(super) fn video_filters(
    project: &Project,
    info: &MediaInfo,
    geo: &Geometry,
    kept: &[Span],
) -> Vec<String> {
    let mut filters = Vec::new();
    match project.rotation {
        90 => filters.push("transpose=clock".into()),
        270 => filters.push("transpose=cclock".into()),
        _ => {}
    }
    let half_turn = project.rotation == 180;
    if project.flip_x != half_turn {
        filters.push("hflip".into());
    }
    if project.flip_y != half_turn {
        filters.push("vflip".into());
    }
    let (cw, ch) = geo.content;
    match zoom_mode(zoom_points(project, kept)) {
        Zoom::None => {
            if let Some((crop_w, crop_h, crop_x, crop_y)) = geo.crop {
                filters.push(format!("crop={crop_w}:{crop_h}:{crop_x}:{crop_y}"));
            }
            if geo.cropped != geo.content {
                filters.push(format!("scale={cw}:{ch}:flags=bicubic"));
            }
        }
        Zoom::Static(rect) => {
            let outer = project.crop.unwrap_or_default();
            let (width, height) = project.frame_size(info);
            let (crop_w, crop_h, crop_x, crop_y) =
                pixel_crop(&compose(&outer, &rect), width.max(2), height.max(2));
            filters.push(format!("crop={crop_w}:{crop_h}:{crop_x}:{crop_y}"));
            if (crop_w, crop_h) != geo.content {
                filters.push(format!("scale={cw}:{ch}:flags=bicubic"));
            }
        }
        Zoom::Moving(points) => {
            if let Some((crop_w, crop_h, crop_x, crop_y)) = geo.crop {
                filters.push(format!("crop={crop_w}:{crop_h}:{crop_x}:{crop_y}"));
            }
            let zx = zoom_expr(&points, |rect| rect.left);
            let zy = zoom_expr(&points, |rect| rect.top);
            let zw = zoom_expr(&points, |rect| rect.width);
            let zh = zoom_expr(&points, |rect| rect.height);
            filters.push(format!(
                "scale=w='2*ceil({cw}/(2*({zw})))':h='2*ceil({ch}/(2*({zh})))':eval=frame:flags=bicubic"
            ));
            filters.push(format!(
                "crop=w={cw}:h={ch}:x='({zx})*{cw}/({zw})':y='({zy})*{ch}/({zh})'"
            ));
        }
    }
    filters.push("setsar=1".into());
    if let Some((pad_x, pad_y)) = geo.pad {
        filters.push(format!(
            "pad={}:{}:{pad_x}:{pad_y}:black",
            geo.out.0, geo.out.1
        ));
    }
    filters
}
