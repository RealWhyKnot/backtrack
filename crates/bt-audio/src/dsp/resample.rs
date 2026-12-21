use std::f64::consts::PI;

use bt_num::{f64_to_f32, float_to_int, int_to_f64, saturate};

const BASE_HALF_TAPS: usize = 16;
const PHASES: usize = 256;
const KAISER_BETA: f64 = 8.0;
const PASSBAND: f64 = 0.92;

pub(crate) struct Resampler {
    nominal_step: f64,
    step: f64,
    half: usize,
    taps: usize,
    table: Vec<f32>,
    kernel: Vec<f32>,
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
            kernel: vec![0.0; taps],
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
        loop {
            let base = self.pos.floor();
            let center = float_to_int::<usize, _>(base);
            if center + self.half >= frames {
                break;
            }
            let frac = self.pos - base;
            self.fill_kernel(frac);
            let first = center + 1 - self.half;
            let window = &self.history[first * 2..(first + self.taps) * 2];
            let mut left = 0.0f32;
            let mut right = 0.0f32;
            for (tap, pair) in self.kernel.iter().zip(window.as_chunks::<2>().0) {
                left += tap * pair[0];
                right += tap * pair[1];
            }
            emit([left, right]);
            produced += 1;
            self.pos += self.step;
        }
        self.compact();
        produced
    }

    fn fill_kernel(&mut self, frac: f64) {
        let scaled = frac * int_to_f64(PHASES);
        let phase = float_to_int::<usize, _>(scaled).min(PHASES - 1);
        let blend = f64_to_f32(scaled - int_to_f64(phase));
        let row_a = &self.table[phase * self.taps..(phase + 1) * self.taps];
        let row_b = &self.table[(phase + 1) * self.taps..(phase + 2) * self.taps];
        for ((tap, val_a), val_b) in self.kernel.iter_mut().zip(row_a).zip(row_b) {
            *tap = val_a + (val_b - val_a) * blend;
        }
    }

    fn compact(&mut self) {
        let keep_from =
            float_to_int::<i64, _>(self.pos.floor()) + 1 - saturate::<i64, _>(self.half);
        if keep_from <= 0 {
            return;
        }
        let drop = saturate::<usize, _>(keep_from).min(self.history.len() / 2);
        self.history.drain(..drop * 2);
        self.history_start += saturate::<i64, _>(drop);
        self.pos -= int_to_f64(drop);
    }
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
