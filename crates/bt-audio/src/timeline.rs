use std::sync::Arc;

use bt_core::clock::Hns;
use bt_num::{int_to_f64, saturate};

use crate::dsp::resample::Resampler;
use crate::lane::Lane;
use crate::source::Capture;

pub(crate) const OUTPUT_RATE: u32 = 48_000;
pub(crate) const SILENCE_MARGIN: Hns = Hns(2_000_000);
const RESYNC_SECONDS: f64 = 0.03;
const SETTLED_SECONDS: f64 = 0.004;
const UNSETTLED_PACKETS: u32 = 3;
const ERROR_SMOOTHING: f64 = 0.05;
const STEER_PER_SECOND_OF_ERROR: f64 = 0.5;
const STEER_LIMIT: f64 = 0.002;

pub(crate) fn index_at(zero: Hns, time: Hns) -> i64 {
    saturate::<i64, _>(
        (i128::from(time.0 - zero.0) * i128::from(OUTPUT_RATE))
            .div_euclid(i128::from(Hns::PER_SECOND)),
    )
}

pub(crate) fn index_at_or_after(zero: Hns, time: Hns) -> i64 {
    let scaled = i128::from(time.0 - zero.0) * i128::from(OUTPUT_RATE);
    let per = i128::from(Hns::PER_SECOND);
    saturate::<i64, _>(scaled.div_euclid(per) + i128::from(scaled.rem_euclid(per) != 0))
}

pub(crate) fn time_of(zero: Hns, index: i64) -> f64 {
    int_to_f64(zero.0) + int_to_f64(index) * int_to_f64(Hns::PER_SECOND) / f64::from(OUTPUT_RATE)
}

pub(crate) struct Conditioner {
    zero: Hns,
    lane: Arc<Lane>,
    next: i64,
    rate: u32,
    resampler: Option<Resampler>,
    input_frames: i64,
    error: f64,
    unsettled: u32,
    last_data: Option<Hns>,
    resyncs: u64,
    scratch: Vec<[f32; 2]>,
}

impl Conditioner {
    pub(crate) fn new(zero: Hns, lane: Arc<Lane>) -> Conditioner {
        let next = lane.origin();
        Conditioner {
            zero,
            lane,
            next,
            rate: 0,
            resampler: None,
            input_frames: 0,
            error: 0.0,
            unsettled: 0,
            last_data: None,
            resyncs: 0,
            scratch: Vec::with_capacity(4096),
        }
    }

    pub(crate) fn push(&mut self, capture: &Capture<'_>) {
        let frames = capture.frames();
        if frames == 0 || capture.rate == 0 {
            return;
        }
        self.last_data = Some(capture.arrival);
        let continuing =
            self.resampler.is_some() && capture.rate == self.rate && !capture.discontinuity;
        let in_sync = continuing && self.steer(capture);
        if !in_sync && !self.restart_at(capture) {
            self.input_frames += saturate::<i64, _>(frames);
            return;
        }
        let Some(resampler) = self.resampler.as_mut() else {
            return;
        };
        resampler.push(capture.stereo);
        self.input_frames += saturate::<i64, _>(frames);
        self.scratch.clear();
        let scratch = &mut self.scratch;
        let produced = resampler.pull(|frame| scratch.push(frame));
        self.lane.write(&self.scratch);
        self.next += saturate::<i64, _>(produced);
    }

    pub(crate) fn idle(&mut self, now: Hns) {
        let quiet = self
            .last_data
            .is_none_or(|last| now.0 - last.0 >= SILENCE_MARGIN.0);
        if !quiet {
            return;
        }
        let target = index_at(self.zero, Hns(now.0 - SILENCE_MARGIN.0));
        if target > self.next {
            self.lane
                .write_silence(saturate::<usize, _>(target - self.next));
            self.next = target;
            self.resampler = None;
        }
    }

    fn steer(&mut self, capture: &Capture<'_>) -> bool {
        let Some(resampler) = self.resampler.as_mut() else {
            return false;
        };
        let input_offset = resampler.position() - int_to_f64(self.input_frames);
        let input_time = int_to_f64(capture.time.0)
            + input_offset * int_to_f64(Hns::PER_SECOND) / f64::from(self.rate);
        let error = (input_time - time_of(self.zero, self.next)) / int_to_f64(Hns::PER_SECOND);
        if error.abs() > RESYNC_SECONDS {
            return false;
        }
        if error.abs() > SETTLED_SECONDS {
            self.unsettled += 1;
            return self.unsettled < UNSETTLED_PACKETS;
        }
        self.unsettled = 0;
        self.error += ERROR_SMOOTHING * (error - self.error);
        let correction = (self.error * STEER_PER_SECOND_OF_ERROR).clamp(-STEER_LIMIT, STEER_LIMIT);
        let nominal = resampler.nominal_step();
        resampler.set_step(nominal * (1.0 - correction));
        true
    }

    fn restart_at(&mut self, capture: &Capture<'_>) -> bool {
        if self.resampler.is_some() {
            self.resyncs += 1;
        }
        self.resampler = None;
        self.rate = capture.rate;
        self.error = 0.0;
        self.unsettled = 0;
        let first = index_at_or_after(self.zero, capture.time);
        if first > self.next {
            self.lane
                .write_silence(saturate::<usize, _>(first - self.next));
            self.next = first;
        }
        let late_by = time_of(self.zero, self.next) - int_to_f64(capture.time.0);
        let offset = late_by * f64::from(capture.rate) / int_to_f64(Hns::PER_SECOND);
        if offset >= int_to_f64(capture.frames()) {
            return false;
        }
        self.resampler = Some(Resampler::new(
            capture.rate,
            OUTPUT_RATE,
            self.input_frames,
            offset.max(0.0),
        ));
        true
    }
}
