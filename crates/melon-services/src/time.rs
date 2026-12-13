//! ISO-8601 instants as `java.time.Instant` writes and reads them (`DateTimeFormatter.ISO_INSTANT`).

use miraculix::cast::Cast;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SECONDS_PER_DAY: i64 = 86_400;

/// `ISO_INSTANT.format`: `2024-01-02T03:04:05Z`, the fraction in groups of three digits when not zero.
#[must_use]
pub fn format_instant(time: SystemTime) -> String {
    let (seconds, nanos) = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => (after.as_secs().saturating_as::<i64>(), after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            let mut seconds = -before.as_secs().saturating_as::<i64>();
            let mut nanos = before.subsec_nanos();
            if nanos > 0 {
                seconds -= 1;
                nanos = 1_000_000_000 - nanos;
            }
            (seconds, nanos)
        }
    };
    let (year, month, day) = civil_from_days(seconds.div_euclid(SECONDS_PER_DAY));
    let second_of_day = seconds.rem_euclid(SECONDS_PER_DAY);
    let (hour, minute, second) = (
        second_of_day / 3600,
        second_of_day / 60 % 60,
        second_of_day % 60,
    );
    let year = if year > 9999 {
        format!("+{year}")
    } else if year < 0 {
        format!("-{:04}", -year)
    } else {
        format!("{year:04}")
    };
    let fraction = if nanos == 0 {
        String::new()
    } else if nanos % 1_000_000 == 0 {
        format!(".{:03}", nanos / 1_000_000)
    } else if nanos % 1000 == 0 {
        format!(".{:06}", nanos / 1000)
    } else {
        format!(".{nanos:09}")
    };
    format!("{year}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{fraction}Z")
}

/// `Instant.parse` (`ISO_INSTANT`, case-insensitive): `Z` or a `±HH:MM[:SS]` offset, 0-9 fraction digits.
#[must_use]
pub fn parse_instant(text: &str) -> Option<SystemTime> {
    let mut cursor = Cursor { rest: text };
    let negative_year = cursor.eat('-');
    let positive_year = !negative_year && cursor.eat('+');
    let year_digits = cursor.digits_up_to(10)?;
    if year_digits.len() < 4 || (year_digits.len() > 4 && !positive_year && !negative_year) {
        return None;
    }
    let year = year_digits.parse::<i64>().ok()?;
    let year = if negative_year { -year } else { year };
    cursor.expect('-')?;
    let month = cursor.fixed(2)?;
    cursor.expect('-')?;
    let day = cursor.fixed(2)?;
    if !(cursor.eat('T') || cursor.eat('t')) {
        return None;
    }
    let hour = cursor.fixed(2)?;
    cursor.expect(':')?;
    let minute = cursor.fixed(2)?;
    cursor.expect(':')?;
    let mut second = cursor.fixed(2)?;
    let mut nanos = 0;
    if cursor.eat('.') {
        let fraction = cursor.digits_up_to(9)?;
        if fraction.is_empty() {
            return None;
        }
        nanos = format!("{fraction:0<9}").parse::<i64>().ok()?;
    }
    let offset = if cursor.eat('Z') || cursor.eat('z') {
        0
    } else {
        let sign = if cursor.eat('+') {
            1
        } else if cursor.eat('-') {
            -1
        } else {
            return None;
        };
        let hours = cursor.fixed(2)?;
        cursor.expect(':')?;
        let minutes = cursor.fixed(2)?;
        let seconds = if cursor.eat(':') { cursor.fixed(2)? } else { 0 };
        if hours > 18 || minutes > 59 || seconds > 59 {
            return None;
        }
        sign * (hours * 3600 + minutes * 60 + seconds)
    };
    if !cursor.rest.is_empty() {
        return None;
    }
    // `ISO_INSTANT` reads a leap second as the last second of the minute.
    if second == 60 && hour == 23 && minute == 59 {
        second = 59;
    }
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let seconds =
        days_from_civil(year, month, day) * SECONDS_PER_DAY + hour * 3600 + minute * 60 + second
            - offset;
    let nanos = nanos.saturating_as::<u32>();
    if seconds >= 0 {
        UNIX_EPOCH.checked_add(Duration::new(seconds.saturating_as::<u64>(), nanos))
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs((-seconds).saturating_as::<u64>()))?
            .checked_add(Duration::from_nanos(u64::from(nanos)))
    }
}

/// A reader over the instant's text.
struct Cursor<'a> {
    rest: &'a str,
}

impl Cursor<'_> {
    fn eat(&mut self, c: char) -> bool {
        match self.rest.strip_prefix(c) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, c: char) -> Option<()> {
        self.eat(c).then_some(())
    }

    fn digits_up_to(&mut self, max: usize) -> Option<&str> {
        let len = self.rest.bytes().take_while(u8::is_ascii_digit).count();
        if len > max {
            return None;
        }
        let (digits, rest) = self.rest.split_at(len);
        self.rest = rest;
        Some(digits)
    }

    fn fixed(&mut self, len: usize) -> Option<i64> {
        let digits = self.digits_up_to(len)?;
        if digits.len() != len {
            return None;
        }
        digits.parse().ok()
    }
}

fn is_leap_year(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub(crate) fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap_year(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub(crate) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The proleptic Gregorian date of a day since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64, nanos: u32) -> SystemTime {
        UNIX_EPOCH + Duration::new(seconds, nanos)
    }

    #[test]
    fn formats_like_iso_instant() {
        assert_eq!(format_instant(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(format_instant(at(1_704_164_645, 0)), "2024-01-02T03:04:05Z");
        assert_eq!(
            format_instant(at(1_704_164_645, 120_000_000)),
            "2024-01-02T03:04:05.120Z"
        );
        assert_eq!(
            format_instant(at(1_704_164_645, 123_456_000)),
            "2024-01-02T03:04:05.123456Z"
        );
        assert_eq!(
            format_instant(at(1_704_164_645, 100)),
            "2024-01-02T03:04:05.000000100Z"
        );
        assert_eq!(
            format_instant(UNIX_EPOCH - Duration::new(1, 500_000_000)),
            "1969-12-31T23:59:58.500Z"
        );
    }

    #[test]
    fn parses_like_instant_parse() {
        assert_eq!(
            parse_instant("2024-01-02T03:04:05Z"),
            Some(at(1_704_164_645, 0))
        );
        assert_eq!(
            parse_instant("2024-01-02T03:04:05.123456789Z"),
            Some(at(1_704_164_645, 123_456_789))
        );
        assert_eq!(
            parse_instant("2024-01-02t03:04:05.5z"),
            Some(at(1_704_164_645, 500_000_000))
        );
        assert_eq!(
            parse_instant("2024-01-02T05:04:05+02:00"),
            Some(at(1_704_164_645, 0))
        );
        assert_eq!(
            parse_instant("2024-02-29T00:00:00Z"),
            Some(at(1_709_164_800, 0))
        );
        assert_eq!(parse_instant("2023-02-29T00:00:00Z"), None);
        assert_eq!(parse_instant("2024-01-02T03:04Z"), None);
        assert_eq!(parse_instant("2024-01-02T03:04:05"), None);
        assert_eq!(parse_instant("2024-01-02 03:04:05Z"), None);
        assert_eq!(parse_instant("2024-01-02T03:04:05.Z"), None);
    }

    #[test]
    fn round_trips() {
        for time in [
            at(0, 0),
            at(1_772_000_000, 999_000_000),
            at(4_102_444_800, 7_000),
            UNIX_EPOCH - Duration::from_hours(24 * 400),
        ] {
            assert_eq!(parse_instant(&format_instant(time)), Some(time));
        }
    }
}
