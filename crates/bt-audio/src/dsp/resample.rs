use std::f64::consts::PI;

use bt_num::{f64_to_f32, float_to_int, int_to_f64, saturate};

const BASE_HALF_TAPS: usize = 16;
const PHASES: usize = 256;
const KAISER_BETA: f64 = 8.0;
const PASSBAND: f64 = 0.92;
const COMPACT_THRESHOLD: usize = 1024;
const PHASE_EPS: f64 = 1e-7;

pub(crate) struct Resampler {
    nominal_step: f64,
    step: f64,
    half: usize,
    taps: usize,
    table: Vec<f32>,
    history: Vec<f32>,
    history_start: i64,
    pos: f64,
}

impl Resampler {
    pub(crate) fn new(
        input_rate: u32,
        output_rate: u32,
        first_input_frame: i64,
        start_offset: f64,
    ) -> Resampler {
        let nominal_step = f64::from(input_rate) / f64::from(output_rate);
        let stretch = nominal_step.max(1.0);
        let half = float_to_int::<usize, _>((int_to_f64(BASE_HALF_TAPS) * stretch).ceil());
        let taps = half * 2;
        let cutoff = 0.5 * PASSBAND / stretch;
        let table = build_table(half, cutoff);
        Resampler {
            nominal_step,
            step: nominal_step,
            half,
            taps,
            table,
            history: vec![0.0; half * 2],
            history_start: first_input_frame - saturate::<i64, _>(half),
            pos: int_to_f64(half) + start_offset,
        }
    }

    pub(crate) fn nominal_step(&self) -> f64 {
        self.nominal_step
    }

    pub(crate) fn set_step(&mut self, step: f64) {
        self.step = step;
    }

    pub(crate) fn position(&self) -> f64 {
        int_to_f64(self.history_start) + self.pos
    }

    pub(crate) fn push(&mut self, stereo: &[f32]) {
        self.history.extend_from_slice(stereo);
    }

    pub(crate) fn pull(&mut self, mut emit: impl FnMut([f32; 2])) -> usize {
        let frames = self.history.len() / 2;
        let mut produced = 0;
        let taps = self.taps;
        let half = self.half;
        let step = self.step;
        let table = &self.table;
        let history = &self.history;
        let mut pos = self.pos;

        if (step - step.round()).abs() < PHASE_EPS && (pos - pos.round()).abs() < PHASE_EPS {
            let step_frames = float_to_int::<usize, _>(step.round());
            let mut center = float_to_int::<usize, _>(pos.round());
            let row = &table[..taps];
            while center + half < frames {
                let first = center + 1 - half;
                let window = &history[first * 2..(first + taps) * 2];
                let (left, right) = convolve_stereo(row, window);
                emit([left, right]);
                produced += 1;
                center += step_frames;
                pos += step;
            }
            self.pos = pos;
            self.compact();
            return produced;
        }

        loop {
            let base = pos.floor();
            let center = float_to_int::<usize, _>(base);
            if center + half >= frames {
                break;
            }
            let frac = pos - base;
            let first = center + 1 - half;
            let window = &history[first * 2..(first + taps) * 2];
            let (left, right) = if frac < PHASE_EPS {
                convolve_stereo(&table[..taps], window)
            } else {
                let scaled = frac * int_to_f64(PHASES);
                let phase = float_to_int::<usize, _>(scaled).min(PHASES - 1);
                let blend = f64_to_f32(scaled - int_to_f64(phase));
                let row_a = &table[phase * taps..(phase + 1) * taps];
                let row_b = &table[(phase + 1) * taps..(phase + 2) * taps];
                convolve_stereo_lerp(row_a, row_b, blend, window)
            };
            emit([left, right]);
            produced += 1;
            pos += step;
        }
        self.pos = pos;
        self.compact();
        produced
    }

    fn compact(&mut self) {
        let keep_from =
            float_to_int::<i64, _>(self.pos.floor()) + 1 - saturate::<i64, _>(self.half);
        if keep_from <= 0 {
            return;
        }
        let drop_frames = saturate::<usize, _>(keep_from).min(self.history.len() / 2);
        if drop_frames < COMPACT_THRESHOLD && drop_frames * 4 < self.history.len() {
            return;
        }
        self.history.drain(..drop_frames * 2);
        self.history_start += saturate::<i64, _>(drop_frames);
        self.pos -= int_to_f64(drop_frames);
    }
}

pub(crate) struct MonoResampler {
    step: f64,
    half: usize,
    taps: usize,
    table: Vec<f32>,
    history: Vec<f32>,
    pos: f64,
}

impl MonoResampler {
    pub(crate) fn new(input_rate: u32, output_rate: u32) -> MonoResampler {
        let step = f64::from(input_rate) / f64::from(output_rate);
        let stretch = step.max(1.0);
        let half = float_to_int::<usize, _>((int_to_f64(BASE_HALF_TAPS) * stretch).ceil());
        let taps = half * 2;
        let cutoff = 0.5 * PASSBAND / stretch;
        let table = build_table(half, cutoff);
        MonoResampler {
            step,
            half,
            taps,
            table,
            history: vec![0.0; half],
            pos: int_to_f64(half),
        }
    }

    pub(crate) fn push_stereo(&mut self, stereo: &[f32]) {
        let (pairs, _) = stereo.as_chunks::<2>();
        self.history.reserve(pairs.len());
        self.history
            .extend(pairs.iter().map(|pair| f32::midpoint(pair[0], pair[1])));
    }

    pub(crate) fn pull(&mut self, mut emit: impl FnMut(f32)) -> usize {
        let frames = self.history.len();
        let mut produced = 0;
        let taps = self.taps;
        let half = self.half;
        let step = self.step;
        let table = &self.table;
        let history = &self.history;
        let mut pos = self.pos;

        if (step - step.round()).abs() < PHASE_EPS && (pos - pos.round()).abs() < PHASE_EPS {
            let step_frames = float_to_int::<usize, _>(step.round());
            let mut center = float_to_int::<usize, _>(pos.round());
            let row = &table[..taps];
            while center + half < frames {
                let first = center + 1 - half;
                let sample = convolve_mono(row, &history[first..first + taps]);
                emit(sample);
                produced += 1;
                center += step_frames;
                pos += step;
            }
            self.pos = pos;
            self.compact();
            return produced;
        }

        loop {
            let base = pos.floor();
            let center = float_to_int::<usize, _>(base);
            if center + half >= frames {
                break;
            }
            let frac = pos - base;
            let first = center + 1 - half;
            let window = &history[first..first + taps];
            let sample = if frac < PHASE_EPS {
                convolve_mono(&table[..taps], window)
            } else {
                let scaled = frac * int_to_f64(PHASES);
                let phase = float_to_int::<usize, _>(scaled).min(PHASES - 1);
                let blend = f64_to_f32(scaled - int_to_f64(phase));
                let row_a = &table[phase * taps..(phase + 1) * taps];
                let row_b = &table[(phase + 1) * taps..(phase + 2) * taps];
                convolve_mono_lerp(row_a, row_b, blend, window)
            };
            emit(sample);
            produced += 1;
            pos += step;
        }
        self.pos = pos;
        self.compact();
        produced
    }

    fn compact(&mut self) {
        let keep_from =
            float_to_int::<i64, _>(self.pos.floor()) + 1 - saturate::<i64, _>(self.half);
        if keep_from <= 0 {
            return;
        }
        let drop_frames = saturate::<usize, _>(keep_from).min(self.history.len());
        if drop_frames < COMPACT_THRESHOLD && drop_frames * 2 < self.history.len() {
            return;
        }
        self.history.drain(..drop_frames);
        self.pos -= int_to_f64(drop_frames);
    }
}

#[inline]
fn convolve_stereo(row: &[f32], window: &[f32]) -> (f32, f32) {
    let mut left = [0.0f32; 2];
    let mut right = [0.0f32; 2];
    let (row_chunks, row_rem) = row.as_chunks::<2>();
    let (win_chunks, win_rem) = window.as_chunks::<4>();
    for (taps, frames) in row_chunks.iter().zip(win_chunks) {
        left[0] += taps[0] * frames[0];
        right[0] += taps[0] * frames[1];
        left[1] += taps[1] * frames[2];
        right[1] += taps[1] * frames[3];
    }
    for (&tap, pair) in row_rem.iter().zip(win_rem.as_chunks::<2>().0) {
        left[0] += tap * pair[0];
        right[0] += tap * pair[1];
    }
    (left[0] + left[1], right[0] + right[1])
}

#[inline]
fn convolve_stereo_lerp(row_a: &[f32], row_b: &[f32], blend: f32, window: &[f32]) -> (f32, f32) {
    let mut lo_left = [0.0f32; 2];
    let mut hi_left = [0.0f32; 2];
    let mut lo_right = [0.0f32; 2];
    let mut hi_right = [0.0f32; 2];
    let (chunks_a, rem_a) = row_a.as_chunks::<2>();
    let (chunks_b, rem_b) = row_b.as_chunks::<2>();
    let (win_chunks, win_rem) = window.as_chunks::<4>();
    for ((val_a, val_b), frames) in chunks_a.iter().zip(chunks_b).zip(win_chunks) {
        lo_left[0] += val_a[0] * frames[0];
        hi_left[0] += val_b[0] * frames[0];
        lo_right[0] += val_a[0] * frames[1];
        hi_right[0] += val_b[0] * frames[1];
        lo_left[1] += val_a[1] * frames[2];
        hi_left[1] += val_b[1] * frames[2];
        lo_right[1] += val_a[1] * frames[3];
        hi_right[1] += val_b[1] * frames[3];
    }
    for ((&val_a, &val_b), pair) in rem_a.iter().zip(rem_b).zip(win_rem.as_chunks::<2>().0) {
        lo_left[0] += val_a * pair[0];
        hi_left[0] += val_b * pair[0];
        lo_right[0] += val_a * pair[1];
        hi_right[0] += val_b * pair[1];
    }
    let left_lo = lo_left[0] + lo_left[1];
    let left_hi = hi_left[0] + hi_left[1];
    let right_lo = lo_right[0] + lo_right[1];
    let right_hi = hi_right[0] + hi_right[1];
    (
        left_lo + (left_hi - left_lo) * blend,
        right_lo + (right_hi - right_lo) * blend,
    )
}

#[inline]
fn convolve_mono(row: &[f32], window: &[f32]) -> f32 {
    let mut acc = [0.0f32; 4];
    let (row_chunks, row_rem) = row.as_chunks::<4>();
    let (win_chunks, win_rem) = window.as_chunks::<4>();
    for (taps, samples) in row_chunks.iter().zip(win_chunks) {
        acc[0] += taps[0] * samples[0];
        acc[1] += taps[1] * samples[1];
        acc[2] += taps[2] * samples[2];
        acc[3] += taps[3] * samples[3];
    }
    for (&tap, &sample) in row_rem.iter().zip(win_rem) {
        acc[0] += tap * sample;
    }
    (acc[0] + acc[1]) + (acc[2] + acc[3])
}

#[inline]
fn convolve_mono_lerp(row_a: &[f32], row_b: &[f32], blend: f32, window: &[f32]) -> f32 {
    let mut lo = [0.0f32; 4];
    let mut hi = [0.0f32; 4];
    let (chunks_a, rem_a) = row_a.as_chunks::<4>();
    let (chunks_b, rem_b) = row_b.as_chunks::<4>();
    let (win_chunks, win_rem) = window.as_chunks::<4>();
    for ((val_a, val_b), samples) in chunks_a.iter().zip(chunks_b).zip(win_chunks) {
        lo[0] += val_a[0] * samples[0];
        hi[0] += val_b[0] * samples[0];
        lo[1] += val_a[1] * samples[1];
        hi[1] += val_b[1] * samples[1];
        lo[2] += val_a[2] * samples[2];
        hi[2] += val_b[2] * samples[2];
        lo[3] += val_a[3] * samples[3];
        hi[3] += val_b[3] * samples[3];
    }
    for ((&val_a, &val_b), &sample) in rem_a.iter().zip(rem_b).zip(win_rem) {
        lo[0] += val_a * sample;
        hi[0] += val_b * sample;
    }
    let sum_lo = (lo[0] + lo[1]) + (lo[2] + lo[3]);
    let sum_hi = (hi[0] + hi[1]) + (hi[2] + hi[3]);
    sum_lo + (sum_hi - sum_lo) * blend
}

fn build_table(half: usize, cutoff: f64) -> Vec<f32> {
    let taps = half * 2;
    let mut table = vec![0.0f32; (PHASES + 1) * taps];
    let norm = bessel_i0(KAISER_BETA);
    let mut values = vec![0.0f64; taps];
    for phase in 0..=PHASES {
        let frac = int_to_f64(phase) / int_to_f64(PHASES);
        let row = &mut table[phase * taps..(phase + 1) * taps];
        let mut sum = 0.0;
        for (idx, value) in values.iter_mut().enumerate() {
            let offset = int_to_f64(idx) + 1.0 - int_to_f64(half) - frac;
            let ratio = offset / int_to_f64(half);
            let window = if ratio.abs() >= 1.0 {
                0.0
            } else {
                bessel_i0(KAISER_BETA * (1.0 - ratio * ratio).sqrt()) / norm
            };
            *value = 2.0 * cutoff * sinc(2.0 * cutoff * offset) * window;
            sum += *value;
        }
        for (slot, value) in row.iter_mut().zip(values.iter()) {
            *slot = f64_to_f32(value / sum);
        }
    }
    table
}

fn sinc(arg: f64) -> f64 {
    if arg.abs() < 1e-12 {
        1.0
    } else {
        (PI * arg).sin() / (PI * arg)
    }
}

fn bessel_i0(arg: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let half = arg / 2.0;
    for iter_idx in 1..64 {
        term *= half / f64::from(iter_idx);
        let square = term * term;
        sum += square;
        if square < sum * 1e-17 {
            break;
        }
    }
    sum
}
