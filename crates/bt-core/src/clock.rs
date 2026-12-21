use std::sync::OnceLock;

use bt_num::{float_to_int, int_to_f64, saturate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hns(pub i64);

impl Hns {
    pub const PER_SECOND: i64 = 10_000_000;

    #[must_use]
    pub fn from_secs_f64(secs: f64) -> Hns {
        Hns(float_to_int::<i64, _>(
            (secs * int_to_f64(Self::PER_SECOND)).round(),
        ))
    }

    #[must_use]
    pub fn as_secs_f64(self) -> f64 {
        int_to_f64(self.0) / int_to_f64(Self::PER_SECOND)
    }

    #[must_use]
    pub fn to_timescale(self, timescale: u32) -> i64 {
        saturate::<i64, _>(
            i128::from(self.0) * i128::from(timescale) / i128::from(Self::PER_SECOND),
        )
    }

    #[must_use]
    pub fn from_timescale(value: i64, timescale: u32) -> Hns {
        Hns(saturate::<i64, _>(
            i128::from(value) * i128::from(Self::PER_SECOND) / i128::from(timescale),
        ))
    }
}

#[must_use]
pub fn now() -> Hns {
    #[cfg(windows)]
    {
        qpc_now()
    }
    #[cfg(not(windows))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        let start = *START.get_or_init(std::time::Instant::now);
        Hns((start.elapsed().as_nanos() / 100) as i64)
    }
}

#[cfg(windows)]
fn qpc_now() -> Hns {
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    static FREQ: OnceLock<i64> = OnceLock::new();
    let freq = *FREQ.get_or_init(|| {
        let mut raw_freq = 0i64;
        // SAFETY: `raw_freq` is a writable local.
        unsafe { QueryPerformanceFrequency(&raw mut raw_freq) }.ok();
        if raw_freq <= 0 { 10_000_000 } else { raw_freq }
    });
    let mut counter = 0i64;
    // SAFETY: `counter` is a writable local.
    unsafe { QueryPerformanceCounter(&raw mut counter) }.ok();
    Hns::from_qpc(counter, freq)
}

impl Hns {
    #[must_use]
    pub fn from_qpc(counter: i64, freq: i64) -> Hns {
        Hns(saturate::<i64, _>(
            i128::from(counter) * i128::from(Self::PER_SECOND) / i128::from(freq),
        ))
    }
}
