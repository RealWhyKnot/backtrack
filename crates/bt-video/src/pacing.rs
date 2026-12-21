use bt_core::clock::Hns;
use bt_num::saturate;

pub(crate) const TIMESCALE: u32 = 90_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pacer {
    fps: u32,
    zero: Hns,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Due {
    pub tick: u64,
    pub skipped: u64,
}

impl Pacer {
    pub(crate) fn new(fps: u32, zero: Hns) -> Pacer {
        Pacer {
            fps: fps.clamp(1, 1000),
            zero,
        }
    }

    pub(crate) fn fps(&self) -> u32 {
        self.fps
    }

    pub(crate) fn tick_time(&self, tick: u64) -> Hns {
        let offset = i128::from(tick) * i128::from(Hns::PER_SECOND) / i128::from(self.fps);
        Hns(self.zero.0 + saturate::<i64, _>(offset))
    }

    pub(crate) fn tick_at(&self, time: Hns) -> u64 {
        let since = i128::from((time.0 - self.zero.0).max(0));
        saturate::<u64, _>(since * i128::from(self.fps) / i128::from(Hns::PER_SECOND))
    }

    pub(crate) fn due(&self, now: Hns, last: Option<u64>) -> Option<Due> {
        let tick = self.tick_at(now);
        match last {
            None => Some(Due { tick, skipped: 0 }),
            Some(last) if tick > last => Some(Due {
                tick,
                skipped: tick - last - 1,
            }),
            Some(_) => None,
        }
    }

    pub(crate) fn wait_until_next(&self, now: Hns, last: u64) -> Hns {
        let next = self.tick_time(last + 1);
        Hns((next.0 - now.0).max(0))
    }

    pub(crate) fn pts(&self, tick: u64) -> i64 {
        saturate::<i64, _>(
            (u128::from(tick) * u128::from(TIMESCALE) + u128::from(self.fps) / 2)
                / u128::from(self.fps),
        )
    }

    pub(crate) fn duration(&self, tick: u64) -> u32 {
        saturate::<u32, _>(self.pts(tick + 1) - self.pts(tick))
    }

    pub(crate) fn sample_time(&self, tick: u64) -> i64 {
        saturate::<i64, _>(i128::from(tick) * i128::from(Hns::PER_SECOND) / i128::from(self.fps))
    }

    pub(crate) fn sample_duration(&self) -> i64 {
        Hns::PER_SECOND / i64::from(self.fps)
    }

    pub(crate) fn tick_from_sample_time(&self, time: i64) -> u64 {
        let scaled = i128::from(time.max(0)) * i128::from(self.fps);
        saturate::<u64, _>((scaled + i128::from(Hns::PER_SECOND) / 2) / i128::from(Hns::PER_SECOND))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyframeGrid {
    period: u64,
    anchor: Option<u64>,
    next: u64,
}

impl KeyframeGrid {
    pub(crate) fn new(period_ticks: u64) -> KeyframeGrid {
        KeyframeGrid {
            period: period_ticks.max(1),
            anchor: None,
            next: 0,
        }
    }

    pub(crate) fn due(&self, tick: u64) -> bool {
        self.anchor.is_none() || tick >= self.next
    }

    pub(crate) fn sent(&mut self, tick: u64) {
        let anchor = *self.anchor.get_or_insert(tick);
        let lines = tick.saturating_sub(anchor) / self.period + 1;
        self.next = anchor + lines * self.period;
    }
}
