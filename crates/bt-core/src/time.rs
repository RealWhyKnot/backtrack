use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::civil::DateTime;
use jiff::fmt::strtime;
use jiff::tz::{AmbiguousOffset, Offset, TimeZone};
use jiff::{SignedDuration, Timestamp};

pub const CLIP_FORMAT: &str = "%Y-%m-%d %H-%M-%S";
const LOG_FORMAT: &str = "%Y-%m-%d %H:%M:%S%.3f";
const COMPACT_FORMAT: &str = "%Y%m%d-%H%M%S%3f";

static ZONE_WARNED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug)]
pub struct Zone(TimeZone);

impl Zone {
    #[must_use]
    pub fn system() -> Zone {
        Zone(known_or_utc(TimeZone::try_system(), &ZONE_WARNED))
    }

    #[must_use]
    pub fn fixed(seconds: i32) -> Option<Zone> {
        Offset::from_seconds(seconds)
            .ok()
            .map(|offset| Zone(TimeZone::fixed(offset)))
    }

    fn offset_at(&self, at: DateTime) -> AmbiguousOffset {
        self.0.to_ambiguous_timestamp(at).offset()
    }

    fn offset_just_before(&self, at: DateTime) -> Option<AmbiguousOffset> {
        let earlier = at.checked_sub(SignedDuration::from_nanos(1)).ok()?;
        Some(self.offset_at(earlier))
    }

    fn unix_for(&self, at: DateTime) -> Option<i64> {
        let offset = match (self.offset_at(at), self.offset_just_before(at)) {
            (AmbiguousOffset::Gap { .. }, Some(AmbiguousOffset::Gap { .. })) => return None,
            (AmbiguousOffset::Unambiguous { .. }, Some(AmbiguousOffset::Fold { before, .. }))
            | (AmbiguousOffset::Gap { before, .. } | AmbiguousOffset::Fold { before, .. }, _) => {
                before
            }
            (AmbiguousOffset::Unambiguous { offset }, _) => offset,
        };
        offset.to_timestamp(at).ok().map(Timestamp::as_second)
    }
}

fn known_or_utc(found: Result<TimeZone, jiff::Error>, warned: &AtomicBool) -> TimeZone {
    found.unwrap_or_else(|error| {
        if !warned.swap(true, Ordering::Relaxed) {
            tracing::warn!("couldn't read the system time zone, so times use UTC: {error}");
        }
        TimeZone::unknown()
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil(DateTime);

impl Civil {
    #[must_use]
    pub fn new(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Option<Civil> {
        DateTime::new(
            i16::try_from(year).ok()?,
            i8::try_from(month).ok()?,
            i8::try_from(day).ok()?,
            i8::try_from(hour).ok()?,
            i8::try_from(minute).ok()?,
            i8::try_from(second).ok()?,
            0,
        )
        .ok()
        .map(Civil)
    }

    #[must_use]
    pub fn parse(text: &str, format: &str) -> Option<Civil> {
        if has_loose_sign(text) {
            return None;
        }
        DateTime::strptime(format, text)
            .ok()
            .or_else(|| DateTime::strptime(format, join_signs(text)?).ok())
            .map(Civil)
    }

    #[must_use]
    pub fn unix_in(self, zone: &Zone) -> Option<i64> {
        zone.unix_for(self.0)
    }

    #[must_use]
    pub fn unix(self) -> Option<i64> {
        self.unix_in(&Zone::system())
    }
}

fn starts_field(head: &str) -> bool {
    head.trim_end()
        .chars()
        .next_back()
        .is_none_or(|ch| !ch.is_ascii_digit())
}

fn has_loose_sign(text: &str) -> bool {
    text.char_indices().any(|(at, ch)| {
        matches!(ch, '+' | '-')
            && text[at + 1..].starts_with(char::is_whitespace)
            && starts_field(&text[..at])
    })
}

fn join_signs(text: &str) -> Option<String> {
    let mut joined = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['+', '-']) {
        let head = &rest[..at];
        let kept = if starts_field(head) {
            head.trim_end()
        } else {
            head
        };
        joined.push_str(kept);
        joined.push_str(&rest[at..=at]);
        rest = &rest[at + 1..];
    }
    joined.push_str(rest);
    (joined.len() < text.len()).then_some(joined)
}

#[must_use]
pub fn now_unix() -> i64 {
    Timestamp::now().as_second()
}

#[must_use]
pub fn now_unix_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

#[must_use]
pub fn unix_of(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => {
            let before = before.duration();
            let whole = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);
            let partial = i64::from(before.subsec_nanos() > 0);
            whole.saturating_add(partial).saturating_neg()
        }
    }
}

fn render(unix_ms: i64, zone: &Zone, format: &str) -> Option<String> {
    let at = Timestamp::from_millisecond(unix_ms).ok()?;
    strtime::format(format, zone.0.to_datetime(at)).ok()
}

#[must_use]
pub fn clip_stamp_in(unix: i64, zone: &Zone) -> Option<String> {
    render(unix.checked_mul(1000)?, zone, CLIP_FORMAT)
}

#[must_use]
pub fn clip_stamp(unix: i64) -> String {
    let zone = Zone::system();
    clip_stamp_in(unix, &zone)
        .or_else(|| clip_stamp_in(now_unix(), &zone))
        .unwrap_or_default()
}

#[must_use]
pub fn log_stamp_in(unix_ms: i64, zone: &Zone) -> Option<String> {
    render(unix_ms, zone, LOG_FORMAT)
}

#[must_use]
pub fn log_stamp() -> String {
    log_stamp_in(now_unix_ms(), &Zone::system()).unwrap_or_default()
}

#[must_use]
pub fn compact_stamp_in(unix_ms: i64, zone: &Zone) -> Option<String> {
    render(unix_ms, zone, COMPACT_FORMAT)
}

#[must_use]
pub fn compact_stamp() -> String {
    compact_stamp_in(now_unix_ms(), &Zone::system()).unwrap_or_default()
}
