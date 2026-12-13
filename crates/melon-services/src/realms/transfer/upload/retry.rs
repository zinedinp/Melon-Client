//! `UploadRetry`: which statuses are retried, how long to wait, and the cancellable sleep.

use super::error::RealmsUploadError;
use crate::realms::cancel::{Cancellation, SLEEP_SLICE};
use crate::time::{days_from_civil, days_in_month};
use miraculix::cast::Cast;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// `UploadRetry.MAX_ATTEMPTS`.
pub(crate) const MAX_ATTEMPTS: u32 = 5;

/// The time, sleeping and jitter the upload uses, swappable in tests.
pub trait UploadClock: Send + Sync {
    /// `Instant.now()`.
    fn now(&self) -> SystemTime;
    /// `Thread.sleep` for one slice.
    fn sleep(&self, duration: Duration);
    /// `ThreadLocalRandom.nextDouble(0.5, 1.5)`.
    fn jitter(&self) -> f64;
}

/// The real clock, with a xorshift jitter (no `rand` dependency here).
#[derive(Debug, Default)]
pub struct SystemClock;

impl UploadClock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn jitter(&self) -> f64 {
        static STATE: AtomicU64 = AtomicU64::new(0);
        let mut x = STATE.load(Ordering::Relaxed);
        if x == 0 {
            x = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0x9E37_79B9_7F4A_7C15, |since| {
                    since.as_nanos().wrapping_as::<u64>()
                })
                | 1;
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        STATE.store(x, Ordering::Relaxed);
        0.5 + (x >> 11).nearest_as::<f64>() / (1u64 << 53).nearest_as::<f64>()
    }
}

/// `UploadRetry`.
#[derive(Clone)]
pub(crate) struct UploadRetry {
    pub(crate) clock: Arc<dyn UploadClock>,
}

impl fmt::Debug for UploadRetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UploadRetry")
    }
}

impl UploadRetry {
    pub(crate) fn new(clock: Arc<dyn UploadClock>) -> Self {
        Self { clock }
    }

    /// `isSuccessful`: 2xx.
    pub(crate) fn is_successful(status: i32) -> bool {
        (200..300).contains(&status)
    }

    /// `isTransient`: 408, 429 and 5xx.
    pub(crate) fn is_transient(status: i32) -> bool {
        status == 408 || status == 429 || (500..600).contains(&status)
    }

    /// `delayFromHeader`: the `Retry-After` (seconds or an RFC 1123 date), else an exponential
    /// backoff of 1 s doubled per attempt up to 30 s, times 0.5 to 1.5.
    pub(crate) fn delay_from_header(&self, value: Option<&str>, attempt: u32) -> Duration {
        if let Some(delay) = value.and_then(|value| self.retry_after(value.trim())) {
            return delay;
        }
        let backoff = (1000u64 << attempt.min(5)).min(30_000);
        let millis = (backoff.nearest_as::<f64>() * self.clock.jitter()).round();
        Duration::from_millis(millis.saturating_as::<u64>())
    }

    fn retry_after(&self, value: &str) -> Option<Duration> {
        if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
            return value.parse::<u64>().ok().map(Duration::from_secs);
        }
        let date = parse_rfc1123(value)?;
        Some(
            date.duration_since(self.clock.now())
                .unwrap_or(Duration::ZERO),
        )
    }

    /// `sleep`: in 100 ms slices, failing as soon as `cancel` is.
    pub(crate) fn sleep(
        &self,
        delay: Duration,
        cancel: &Cancellation,
    ) -> Result<(), RealmsUploadError> {
        if cancel.is_cancelled() {
            return Err(RealmsUploadError::Canceled);
        }
        let mut remaining = delay;
        while !remaining.is_zero() {
            let slice = remaining.min(SLEEP_SLICE);
            self.clock.sleep(slice);
            if cancel.is_cancelled() {
                return Err(RealmsUploadError::Canceled);
            }
            remaining -= slice;
        }
        Ok(())
    }
}

/// `DateTimeFormatter.RFC_1123_DATE_TIME`: `[Day, ]D Mon YYYY HH:MM[:SS] (GMT|±HHMM)`.
pub(crate) fn parse_rfc1123(text: &str) -> Option<SystemTime> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
    let mut text = text;
    if let Some((day, rest)) = text.split_once(", ") {
        if !DAYS.iter().any(|name| day.eq_ignore_ascii_case(name)) {
            return None;
        }
        text = rest;
    }
    let mut parts = text.split(' ');
    let day_text = parts.next()?;
    let month_text = parts.next()?;
    let year_text = parts.next()?;
    let time_text = parts.next()?;
    let zone = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let number = |text: &str, min: usize, max: usize| -> Option<i64> {
        if text.len() < min || text.len() > max || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    };
    let day = number(day_text, 1, 2)?;
    let month = MONTHS
        .iter()
        .position(|name| month_text.eq_ignore_ascii_case(name))?
        .saturating_as::<i64>()
        + 1;
    let year = number(year_text, 4, 4)?;
    let mut time = time_text.split(':');
    let hour = number(time.next()?, 2, 2)?;
    let minute = number(time.next()?, 2, 2)?;
    let second = match time.next() {
        Some(second) => number(second, 2, 2)?,
        None => 0,
    };
    if time.next().is_some()
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let offset = if zone.eq_ignore_ascii_case("GMT") {
        0
    } else {
        let (sign, digits) = match zone.as_bytes().first()? {
            b'+' => (1, &zone[1..]),
            b'-' => (-1, &zone[1..]),
            _ => return None,
        };
        let value = number(digits, 4, 4)?;
        sign * ((value / 100) * 3600 + (value % 100) * 60)
    };
    let seconds =
        days_from_civil(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second - offset;
    match u64::try_from(seconds) {
        Ok(after) => UNIX_EPOCH.checked_add(Duration::from_secs(after)),
        Err(_) => UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs())),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::sync::Mutex;

    /// A clock that only moves when slept on, with no jitter.
    #[derive(Debug)]
    pub(crate) struct FakeClock {
        pub(crate) now: Mutex<SystemTime>,
        pub(crate) slept: Mutex<Duration>,
    }

    impl FakeClock {
        pub(crate) fn at(seconds: u64) -> Arc<Self> {
            Arc::new(Self {
                now: Mutex::new(UNIX_EPOCH + Duration::from_secs(seconds)),
                slept: Mutex::new(Duration::ZERO),
            })
        }

        pub(crate) fn slept(&self) -> Duration {
            *self.slept.lock().unwrap()
        }
    }

    impl UploadClock for FakeClock {
        fn now(&self) -> SystemTime {
            *self.now.lock().unwrap()
        }

        fn sleep(&self, duration: Duration) {
            *self.now.lock().unwrap() += duration;
            *self.slept.lock().unwrap() += duration;
        }

        fn jitter(&self) -> f64 {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::FakeClock;
    use super::*;

    #[test]
    fn statuses() {
        assert!(UploadRetry::is_successful(201));
        assert!(!UploadRetry::is_successful(302));
        for status in [408, 429, 500, 503, 599] {
            assert!(UploadRetry::is_transient(status));
        }
        for status in [400, 401, 404, 600] {
            assert!(!UploadRetry::is_transient(status));
        }
    }

    #[test]
    fn delays() {
        let clock = FakeClock::at(784_111_777);
        let retry = UploadRetry::new(clock.clone());
        assert_eq!(
            retry.delay_from_header(Some(" 7 "), 0),
            Duration::from_secs(7)
        );
        assert_eq!(retry.delay_from_header(None, 0), Duration::from_secs(1));
        assert_eq!(retry.delay_from_header(None, 3), Duration::from_secs(8));
        assert_eq!(
            retry.delay_from_header(Some("soon"), 9),
            Duration::from_secs(30)
        );
        // 1994-11-06T08:49:37Z is 784111777.
        assert_eq!(
            retry.delay_from_header(Some("Sun, 06 Nov 1994 08:50:07 GMT"), 0),
            Duration::from_secs(30)
        );
        assert_eq!(
            retry.delay_from_header(Some("6 Nov 1994 09:50:07 +0100"), 0),
            Duration::from_secs(30)
        );
        assert_eq!(
            retry.delay_from_header(Some("Sun, 06 Nov 1994 08:00:00 GMT"), 0),
            Duration::ZERO
        );
        assert!(parse_rfc1123("Sun, 31 Feb 1994 08:00:00 GMT").is_none());
        assert!(parse_rfc1123("Xyz, 06 Nov 1994 08:00:00 GMT").is_none());
        let real = SystemClock;
        for _ in 0..100 {
            let jitter = real.jitter();
            assert!((0.5..1.5).contains(&jitter));
        }
    }

    #[test]
    fn sleeps_until_cancelled() {
        let clock = FakeClock::at(0);
        let retry = UploadRetry::new(clock.clone());
        let cancel = Cancellation::new();
        retry.sleep(Duration::from_millis(250), &cancel).unwrap();
        assert_eq!(clock.slept(), Duration::from_millis(250));
        cancel.cancel();
        assert_eq!(
            retry.sleep(Duration::from_secs(1), &cancel),
            Err(RealmsUploadError::Canceled)
        );
    }
}
