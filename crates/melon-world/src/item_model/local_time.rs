//! The `local_time` select property (vanilla `LocalTime`).

use chrono::{Datelike, NaiveDateTime, Timelike};
use std::fmt::Write;

/// `LocalTime.get`: now in the machine's time zone, written with the
/// `SimpleDateFormat` `pattern`, or `None` for what it can't write: text
/// fields (month and day names, `a`, `z`) and a fixed `time_zone`.
pub(super) fn now(pattern: &str, time_zone: Option<&str>) -> Option<String> {
    if time_zone.is_some() {
        return None;
    }
    format(pattern, &chrono::Local::now().naive_local())
}

/// The numeric `SimpleDateFormat` fields of `pattern`, padded to their letter count.
fn format(pattern: &str, time: &NaiveDateTime) -> Option<String> {
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\'' {
            if chars.next_if_eq(&'\'').is_some() {
                out.push('\'');
                continue;
            }
            loop {
                match chars.next()? {
                    '\'' if chars.next_if_eq(&'\'').is_some() => out.push('\''),
                    '\'' => break,
                    c => out.push(c),
                }
            }
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            continue;
        }
        let mut width = 1;
        while chars.next_if_eq(&c).is_some() {
            width += 1;
        }
        let hour12 = |hour: u32| {
            if hour.is_multiple_of(12) {
                12
            } else {
                hour % 12
            }
        };
        let value = match c {
            'y' if width == 2 => i64::from(time.year().rem_euclid(100)),
            'y' => i64::from(time.year()),
            'M' if width <= 2 => i64::from(time.month()),
            'd' => i64::from(time.day()),
            'D' => i64::from(time.ordinal()),
            'H' => i64::from(time.hour()),
            'k' => i64::from(if time.hour() == 0 { 24 } else { time.hour() }),
            'K' => i64::from(time.hour() % 12),
            'h' => i64::from(hour12(time.hour())),
            'm' => i64::from(time.minute()),
            's' => i64::from(time.second()),
            'S' => i64::from(time.nanosecond() / 1_000_000),
            _ => return None,
        };
        write!(out, "{value:0width$}").ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    #[test]
    fn writes_the_numeric_fields() {
        let time = NaiveDate::from_ymd_opt(2026, 12, 4)
            .and_then(|d| d.and_hms_opt(0, 7, 9))
            .expect("valid");
        let format = |pattern| super::format(pattern, &time);
        assert_eq!(format("MM-dd").as_deref(), Some("12-04"));
        assert_eq!(
            format("yy/M/d h:mm:ss").as_deref(),
            Some("26/12/4 12:07:09")
        );
        assert_eq!(
            format("'at' HH 'o''clock'").as_deref(),
            Some("at 00 o'clock")
        );
        assert_eq!(format("MMM"), None);
    }
}
