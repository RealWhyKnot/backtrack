use std::sync::mpsc::{self, Receiver};

use bt_audio::{MicTap, TAP_RATE, TapRead};
use bt_num::saturate;
use serde::{Deserialize, Serialize};

use crate::pack::Pack;
use crate::phrases::{Utterance, grammar};
use crate::vosk::{Fed, Model};

#[must_use]
pub fn cooldown_samples() -> u64 {
    u64::from(TAP_RATE) * 2
}
const HEARD_MAX_CHARS: usize = 200;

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

pub fn run(
    pack: &Pack,
    microphone: Option<String>,
    out: &mut dyn FnMut(&Said),
) -> Result<(), String> {
    let model = Model::load(pack)?;
    let mut recognizer = model.recognizer(TAP_RATE, &grammar())?;
    model.trim();
    let heard = hear(microphone)?;
    out(&Said::Ready);
    let mut judge = Judge::default();
    for samples in heard {
        if recognizer.feed(&samples)? == Fed::Finished
            && let Some(said) = judge.utterance(&recognizer.result())
        {
            out(&said);
        }
        judge.elapsed(samples.len());
    }
    if let Some(said) = judge.utterance(&recognizer.final_result()) {
        out(&said);
    }
    Ok(())
}

fn hear(microphone: Option<String>) -> Result<Receiver<Vec<i16>>, String> {
    let (opened_tx, opened_rx) = mpsc::sync_channel(1);
    let (tx, rx) = mpsc::channel();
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
            let mut samples = Vec::with_capacity(saturate::<usize, _>(TAP_RATE));
            loop {
                match tap.read(&mut samples) {
                    TapRead::Stopped => break,
                    TapRead::Quiet => continue,
                    TapRead::Audio => {}
                }
                if samples.is_empty() {
                    continue;
                }
                let full = std::mem::replace(
                    &mut samples,
                    Vec::with_capacity(saturate::<usize, _>(TAP_RATE)),
                );
                if tx.send(full).is_err() {
                    break;
                }
            }
        })
        .map_err(|err| format!("Couldn't start the microphone thread: {err}"))?;
    opened_rx
        .recv()
        .map_err(|err| format!("The microphone thread stopped before it opened: {err}"))??;
    Ok(rx)
}
