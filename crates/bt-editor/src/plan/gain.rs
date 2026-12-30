use std::fmt::Write as _;

use bt_num::float_to_int;

use super::num;
use crate::{AudioRange, Span};

pub(crate) const SAMPLE_RATE: u32 = 48_000;
const RAMP_MS: u32 = 4;

#[derive(Clone, Copy)]
struct Point {
    sample: u64,
    gain: f32,
}

fn expression(out: &mut String, points: &[Point], offset: u64) {
    match points {
        [] => out.push('1'),
        [last] => out.push_str(&num(f64::from(last.gain))),
        [start, end] => {
            let gain = num(f64::from(start.gain));
            if (start.gain - end.gain).abs() < f32::EPSILON || start.sample == end.sample {
                out.push_str(&gain);
            } else {
                let delta = num(f64::from(end.gain - start.gain));
                let _ = write!(
                    out,
                    "{gain}+({delta})*(n+{offset}-{})/{}",
                    start.sample,
                    end.sample - start.sample
                );
            }
        }
        _ => {
            let middle = points.len() / 2;
            let _ = write!(out, "if(lt(n+{offset},{}),", points[middle].sample);
            expression(out, &points[..=middle], offset);
            out.push(',');
            expression(out, &points[middle..], offset);
            out.push(')');
        }
    }
}

pub(crate) fn range_filter(ranges: &[AudioRange], track: u32, kept: &[Span]) -> Option<String> {
    let base = kept.first()?.start;
    let end = kept.last()?.end;
    let sample = |time: f64| float_to_int::<u64, _>((time * f64::from(SAMPLE_RATE)).round());
    let mut edits: Vec<_> = ranges
        .iter()
        .filter(|range| {
            range.track == track && range.start < end && range.end > base && range.volume < 1.0
        })
        .collect();
    if edits.is_empty() {
        return None;
    }
    edits.sort_unstable_by(|left, right| left.start.total_cmp(&right.start));
    let mut points = Vec::with_capacity(edits.len() * 6 + 4);
    let ramp = u64::from(SAMPLE_RATE * RAMP_MS / 1000);
    let mut previous = 0;
    for range in edits {
        let start = sample(range.start);
        let finish = sample(range.end);
        if start > previous {
            if previous > 0 {
                points.push(Point {
                    sample: previous.saturating_add(ramp).min(previous.midpoint(start)),
                    gain: 1.0,
                });
            } else {
                points.push(Point {
                    sample: 0,
                    gain: 1.0,
                });
            }
            points.push(Point {
                sample: start.saturating_sub(ramp).max(previous.midpoint(start)),
                gain: 1.0,
            });
        }
        if range.fade_down > 0.0 {
            points.push(Point {
                sample: start,
                gain: 1.0,
            });
        }
        let low = sample(range.start + range.fade_down).min(finish);
        points.push(Point {
            sample: low,
            gain: range.volume,
        });
        points.push(Point {
            sample: sample(range.end - range.fade_up).max(low),
            gain: range.volume,
        });
        if range.fade_up > 0.0 {
            points.push(Point {
                sample: finish,
                gain: 1.0,
            });
        }
        previous = finish;
    }
    points.push(Point {
        sample: previous.saturating_add(ramp),
        gain: 1.0,
    });
    points.push(Point {
        sample: u64::MAX,
        gain: 1.0,
    });
    let mut filter = String::from(",aeval=exprs='val(ch)*(");
    expression(&mut filter, &points, sample(base));
    filter.push_str(")':channel_layout=same");
    Some(filter)
}
