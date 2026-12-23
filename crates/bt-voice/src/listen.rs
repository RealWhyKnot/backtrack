use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};

use bt_audio::{MicTap, TAP_RATE, TapRead};
use bt_num::{int_to_f64, saturate};
use serde::{Deserialize, Serialize};

use crate::pack::Pack;
use crate::phrases::{Utterance, grammar};
use crate::vosk::{Fed, Model};

#[must_use]
pub fn cooldown_samples() -> u64 {
    u64::from(TAP_RATE) * 2
}
const HEARD_MAX_CHARS: usize = 200;
const MIC_CHUNK_CAPACITY: usize = 1024;
const MIC_POOL_MAX: usize = 4;
const VAD_PREROLL_SAMPLES: usize = 6_400;
const VAD_HANGOVER_SAMPLES: usize = 24_000;
const VAD_FLUSH_SILENCE_SAMPLES: usize = 8_000;
const VAD_MIN_RMS: f64 = 180.0;
const VAD_MIN_PEAK: u16 = 520;
const VAD_NOISE_MULT: f64 = 2.5;
const VAD_FLOOR_INIT: f64 = 120.0;
const VAD_FLOOR_MAX: f64 = 1_200.0;
const VAD_FLOOR_ALPHA_DOWN: f64 = 0.08;
const VAD_FLOOR_ALPHA_UP: f64 = 0.01;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Said {
    Ready,
    Heard {
        text: String,
        seconds: Option<u32>,
        order: bool,
    },
    Failed {
        error: String,
    },
}

impl Said {
    #[must_use]
    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    #[must_use]
    pub fn from_line(line: &str) -> Option<Said> {
        serde_json::from_str(line.trim()).ok()
    }
}

#[derive(Default)]
pub struct Judge {
    cooling: u64,
}

impl Judge {
    pub fn elapsed(&mut self, samples: usize) {
        self.cooling = self.cooling.saturating_sub(saturate::<u64, _>(samples));
    }

    pub fn utterance(&mut self, json: &str) -> Option<Said> {
        let heard = Utterance::parse(json);
        if !heard.addressed() {
            return None;
        }
        let order = heard.order();
        if order.is_some() {
            if self.cooling > 0 {
                return None;
            }
            self.cooling = cooldown_samples();
        }
        let text: String = heard.spoken().chars().take(HEARD_MAX_CHARS).collect();
        Some(Said::Heard {
            text,
            seconds: order.as_ref().and_then(|ord| ord.seconds),
            order: order.is_some(),
        })
    }
}

pub struct VadGate {
    active: bool,
    noise_floor: f64,
    hangover_left: usize,
    preroll: VecDeque<i16>,
    scratch: Vec<i16>,
}

impl Default for VadGate {
    fn default() -> Self {
        Self::new()
    }
}

impl VadGate {
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: false,
            noise_floor: VAD_FLOOR_INIT,
            hangover_left: 0,
            preroll: VecDeque::with_capacity(VAD_PREROLL_SAMPLES + MIC_CHUNK_CAPACITY),
            scratch: Vec::with_capacity(VAD_PREROLL_SAMPLES + MIC_CHUNK_CAPACITY),
        }
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn process<Error>(
        &mut self,
        samples: &[i16],
        mut feed: impl FnMut(&[i16]) -> Result<(), Error>,
    ) -> Result<bool, Error> {
        if samples.is_empty() {
            return Ok(false);
        }
        let (rms, peak) = chunk_energy(samples);
        let threshold = (self.noise_floor * VAD_NOISE_MULT).max(VAD_MIN_RMS);
        let is_voiced = rms >= threshold && peak >= VAD_MIN_PEAK;

        if is_voiced {
            if !self.active {
                self.active = true;
                self.hangover_left = VAD_HANGOVER_SAMPLES;
                self.scratch.clear();
                let (head, tail) = self.preroll.as_slices();
                self.scratch.extend_from_slice(head);
                self.scratch.extend_from_slice(tail);
                self.preroll.clear();
                self.scratch.extend_from_slice(samples);
                feed(&self.scratch)?;
                return Ok(true);
            }
            self.hangover_left = VAD_HANGOVER_SAMPLES;
            feed(samples)?;
            return Ok(true);
        }

        self.update_floor(rms);
        if self.active {
            feed(samples)?;
            self.hangover_left = self.hangover_left.saturating_sub(samples.len());
            if self.hangover_left == 0 {
                self.active = false;
                self.scratch.clear();
                self.scratch.resize(VAD_FLUSH_SILENCE_SAMPLES, 0);
                feed(&self.scratch)?;
            }
            return Ok(true);
        }

        self.push_preroll(samples);
        Ok(false)
    }

    fn update_floor(&mut self, rms: f64) {
        let clamped = rms.min(VAD_FLOOR_MAX);
        let alpha = if clamped < self.noise_floor {
            VAD_FLOOR_ALPHA_DOWN
        } else {
            VAD_FLOOR_ALPHA_UP
        };
        self.noise_floor = (self.noise_floor * (1.0 - alpha) + clamped * alpha).min(VAD_FLOOR_MAX);
    }

    fn push_preroll(&mut self, samples: &[i16]) {
        if samples.len() >= VAD_PREROLL_SAMPLES {
            self.preroll.clear();
            self.preroll
                .extend(&samples[samples.len() - VAD_PREROLL_SAMPLES..]);
            return;
        }
        let excess = (self.preroll.len() + samples.len()).saturating_sub(VAD_PREROLL_SAMPLES);
        if excess > 0 {
            self.preroll.drain(..excess);
        }
        self.preroll.extend(samples);
    }
}

fn chunk_energy(samples: &[i16]) -> (f64, u16) {
    let mut sum_sq = 0u64;
    let mut peak = 0u16;
    for &sample in samples {
        let mag = sample.unsigned_abs();
        peak = peak.max(mag);
        let wide = u64::from(mag);
        sum_sq += wide * wide;
    }
    let rms = (int_to_f64(sum_sq) / int_to_f64(samples.len())).sqrt();
    (rms, peak)
}

pub fn run(
    pack: &Pack,
    microphone: Option<String>,
    out: &mut dyn FnMut(&Said),
) -> Result<(), String> {
    let model = Model::load(pack)?;
    let mut recognizer = model.recognizer(TAP_RATE, &grammar())?;
    model.trim();
    let MicStream { heard, recycle } = hear(microphone)?;
    out(&Said::Ready);
    let mut judge = Judge::default();
    let mut vad = VadGate::new();
    for mut samples in heard {
        let len = samples.len();
        vad.process(&samples, |chunk| {
            if recognizer.feed(chunk)? == Fed::Finished
                && let Some(said) = judge.utterance(&recognizer.result())
            {
                out(&said);
            }
            Ok::<(), String>(())
        })?;
        judge.elapsed(len);
        if samples.capacity() <= MIC_CHUNK_CAPACITY * 8 {
            samples.clear();
            let _ = recycle.send(samples);
        }
    }
    if vad.is_active()
        && let Some(said) = judge.utterance(&recognizer.final_result())
    {
        out(&said);
    }
    Ok(())
}

struct MicStream {
    heard: Receiver<Vec<i16>>,
    recycle: Sender<Vec<i16>>,
}

fn hear(microphone: Option<String>) -> Result<MicStream, String> {
    let (opened_tx, opened_rx) = mpsc::sync_channel(1);
    let (tx, rx) = mpsc::channel();
    let (recycle_tx, recycle_rx) = mpsc::channel::<Vec<i16>>();
    std::thread::Builder::new()
        .name("voice-mic".into())
        .spawn(move || {
            let (mut tap, _stop) = match MicTap::open(microphone) {
                Ok(tap) => {
                    let _ = opened_tx.send(Ok(()));
                    tap
                }
                Err(err) => {
                    let _ = opened_tx.send(Err(err));
                    return;
                }
            };
            let mut pool: Vec<Vec<i16>> = Vec::with_capacity(MIC_POOL_MAX);
            let mut samples = Vec::with_capacity(MIC_CHUNK_CAPACITY);
            loop {
                match tap.read(&mut samples) {
                    TapRead::Stopped => break,
                    TapRead::Quiet => continue,
                    TapRead::Audio => {}
                }
                if samples.is_empty() {
                    continue;
                }
                while let Ok(buf) = recycle_rx.try_recv() {
                    if pool.len() < MIC_POOL_MAX {
                        pool.push(buf);
                    }
                }
                let next = pool
                    .pop()
                    .unwrap_or_else(|| Vec::with_capacity(MIC_CHUNK_CAPACITY));
                let full = std::mem::replace(&mut samples, next);
                if tx.send(full).is_err() {
                    break;
                }
            }
        })
        .map_err(|err| format!("Couldn't start the microphone thread: {err}"))?;
    opened_rx
        .recv()
        .map_err(|err| format!("The microphone thread stopped before it opened: {err}"))??;
    Ok(MicStream {
        heard: rx,
        recycle: recycle_tx,
    })
}
