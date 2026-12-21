use std::sync::Arc;

use bt_num::float_to_int;

use crate::dsp::resample::Resampler;
use crate::engine::StopSignal;
use crate::source::{Poll, Source};

pub const TAP_RATE: u32 = 16_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapRead {
    Audio,
    Quiet,
    Stopped,
}

#[derive(Default)]
pub struct MonoDown {
    rate: u32,
    resampler: Option<Resampler>,
}

impl MonoDown {
    pub fn feed(&mut self, rate: u32, stereo: &[f32], discontinuity: bool, out: &mut Vec<i16>) {
        if rate == 0 {
            return;
        }
        let resampler = match &mut self.resampler {
            Some(resampler) if self.rate == rate && !discontinuity => resampler,
            slot => {
                self.rate = rate;
                slot.insert(Resampler::new(rate, TAP_RATE, 0, 0.0))
            }
        };
        resampler.push(stereo);
        resampler.pull(|[left, right]| {
            let mono = f32::midpoint(left, right).clamp(-1.0, 1.0);
            out.push(float_to_int::<i16, _>(mono * 32767.0));
        });
    }
}

#[derive(Clone)]
pub struct TapStop(Arc<StopSignal>);

impl TapStop {
    pub fn stop(&self) {
        self.0.set();
    }
}

pub struct MicTap {
    source: Box<dyn Source>,
    down: MonoDown,
}

impl MicTap {
    pub fn open(device: Option<String>) -> Result<(MicTap, TapStop), String> {
        let stop = Arc::new(StopSignal::new()?);
        let source = platform::open(device, Arc::clone(&stop))?;
        let tap = MicTap {
            source,
            down: MonoDown::default(),
        };
        Ok((tap, TapStop(stop)))
    }

    pub fn read(&mut self, out: &mut Vec<i16>) -> TapRead {
        match self.source.poll() {
            Poll::Data(capture) => {
                self.down
                    .feed(capture.rate, capture.stereo, capture.discontinuity, out);
                TapRead::Audio
            }
            Poll::Idle { .. } => TapRead::Quiet,
            Poll::Stopped => TapRead::Stopped,
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::Arc;

    use crate::engine::StopSignal;
    use crate::source::Source;
    use crate::win::wasapi::{Endpoint, WasapiSource};

    pub(super) fn open(
        device: Option<String>,
        stop: Arc<StopSignal>,
    ) -> Result<Box<dyn Source>, String> {
        let device = device.filter(|id| !id.is_empty());
        Ok(Box::new(WasapiSource::open(
            Endpoint::Microphone(device),
            stop,
        )?))
    }
}

#[cfg(not(windows))]
mod platform {
    use std::sync::Arc;

    use crate::engine::StopSignal;
    use crate::source::Source;

    pub fn open(
        _device: Option<String>,
        _stop: Arc<StopSignal>,
    ) -> Result<Box<dyn Source>, String> {
        Err("Microphone capture needs Windows.".to_string())
    }
}
