use std::time::Duration;

const WINDOW: Duration = Duration::from_secs(3);
const MIN_COVERAGE: Duration = Duration::from_millis(2500);
const KEEP: usize = 8;

#[derive(Clone, Debug, Default)]
pub(crate) struct GpuWindow {
    last_collect: Option<Duration>,
    samples: Vec<(Duration, f64)>,
}

impl GpuWindow {
    pub(crate) fn record(&mut self, now: Duration, value: Option<f64>) {
        match (self.last_collect, value) {
            (Some(previous), Some(value)) => {
                if let Some(gap) = now.checked_sub(previous).filter(|gap| !gap.is_zero()) {
                    if self.samples.len() == KEEP {
                        self.samples.remove(0);
                    }
                    self.samples.push((gap, value.clamp(0.0, 100.0)));
                    self.last_collect = Some(now);
                }
            }
            _ => self.last_collect = Some(now),
        }
    }

    pub(crate) fn average(&self) -> Option<f64> {
        let mut covered = Duration::ZERO;
        let mut weighted = 0.0;
        for &(span, value) in self.samples.iter().rev() {
            covered += span;
            weighted += span.as_secs_f64() * value;
            if covered >= WINDOW {
                break;
            }
        }
        (covered >= MIN_COVERAGE).then(|| weighted / covered.as_secs_f64())
    }

    pub(crate) fn reset(&mut self) {
        self.last_collect = None;
        self.samples.clear();
    }

    pub(crate) fn is_sampling(&self) -> bool {
        self.last_collect.is_some()
    }
}
