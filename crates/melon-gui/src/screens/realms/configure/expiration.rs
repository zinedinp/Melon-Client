//! `InviteCodeExpiration`: how long an invite code lasts, as the edit screen's slider offers it.

use std::time::{Duration, SystemTime};

/// `InviteCodeExpiration`, in `values()` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteCodeExpiration {
    /// `THIRTY_MINUTES`.
    ThirtyMinutes,
    /// `ONE_HOUR`.
    OneHour,
    /// `SIX_HOURS`.
    SixHours,
    /// `TWELVE_HOURS`.
    TwelveHours,
    /// `ONE_DAY`.
    OneDay,
    /// `SEVEN_DAYS`.
    SevenDays,
    /// `NEVER`.
    Never,
}

/// Seconds in an hour.
const HOUR: u64 = 3600;

impl InviteCodeExpiration {
    /// `values()`.
    pub const ALL: [Self; 7] = [
        Self::ThirtyMinutes,
        Self::OneHour,
        Self::SixHours,
        Self::TwelveHours,
        Self::OneDay,
        Self::SevenDays,
        Self::Never,
    ];

    /// `ordinal()`.
    #[must_use]
    pub fn ordinal(self) -> usize {
        Self::ALL.iter().position(|e| *e == self).unwrap_or(0)
    }

    /// `values()[index]`, clamped to the last.
    #[must_use]
    pub fn by_ordinal(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }

    /// `getLabel()`'s key.
    #[must_use]
    pub fn label_key(self) -> &'static str {
        match self {
            Self::ThirtyMinutes => "mco.configure.world.invite_codes.expiration.30_minutes",
            Self::OneHour => "mco.configure.world.invite_codes.expiration.1_hour",
            Self::SixHours => "mco.configure.world.invite_codes.expiration.6_hours",
            Self::TwelveHours => "mco.configure.world.invite_codes.expiration.12_hours",
            Self::OneDay => "mco.configure.world.invite_codes.expiration.1_day",
            Self::SevenDays => "mco.configure.world.invite_codes.expiration.7_days",
            Self::Never => "mco.configure.world.invite_codes.expiration.never",
        }
    }

    /// `duration`: `None` never expires.
    #[must_use]
    pub fn duration(self) -> Option<Duration> {
        let seconds = match self {
            Self::ThirtyMinutes => HOUR / 2,
            Self::OneHour => HOUR,
            Self::SixHours => 6 * HOUR,
            Self::TwelveHours => 12 * HOUR,
            Self::OneDay => 24 * HOUR,
            Self::SevenDays => 7 * 24 * HOUR,
            Self::Never => return None,
        };
        Some(Duration::from_secs(seconds))
    }

    /// `resolveExpirationDate(currentExpirationDate, selectedExpiration, expirationChanged,
    /// now)`: the code's own date unless the slider moved, else `now` plus the duration.
    #[must_use]
    pub fn resolve_expiration_date(
        current: Option<SystemTime>,
        selected: Self,
        changed: bool,
        now: SystemTime,
    ) -> Option<SystemTime> {
        if !changed {
            return current;
        }
        selected.duration().map(|duration| now + duration)
    }

    /// `closestTo(expirationDate)`: the duration nearest what is left from `now`.
    #[must_use]
    pub fn closest_to(expiration: SystemTime, now: SystemTime) -> Self {
        let remaining = millis_between(now, expiration);
        let mut closest = Self::Never;
        let mut best = u128::MAX;
        for candidate in Self::ALL {
            if let Some(duration) = candidate.duration() {
                let diff = (i128::try_from(duration.as_millis()).unwrap_or(i128::MAX) - remaining)
                    .unsigned_abs();
                if diff < best {
                    best = diff;
                    closest = candidate;
                }
            }
        }
        closest
    }
}

/// `Duration.between(from, to).toMillis()`: negative when `to` is earlier.
fn millis_between(from: SystemTime, to: SystemTime) -> i128 {
    match to.duration_since(from) {
        Ok(ahead) => i128::try_from(ahead.as_millis()).unwrap_or(i128::MAX),
        Err(behind) => -i128::try_from(behind.duration().as_millis()).unwrap_or(i128::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: SystemTime = SystemTime::UNIX_EPOCH;

    fn at(seconds: u64) -> SystemTime {
        NOW + Duration::from_secs(seconds)
    }

    #[test]
    fn values_keep_vanilla_order() {
        assert_eq!(InviteCodeExpiration::ALL.len(), 7);
        assert_eq!(InviteCodeExpiration::Never.ordinal(), 6);
        assert_eq!(
            InviteCodeExpiration::by_ordinal(2),
            InviteCodeExpiration::SixHours
        );
        assert_eq!(
            InviteCodeExpiration::by_ordinal(99),
            InviteCodeExpiration::Never
        );
        assert_eq!(InviteCodeExpiration::Never.duration(), None);
        assert_eq!(
            InviteCodeExpiration::SevenDays.duration(),
            Some(Duration::from_secs(604_800))
        );
    }

    #[test]
    fn the_date_moves_only_with_the_slider() {
        let current = Some(at(100));
        let start = NOW + Duration::from_secs(1_000_000);
        assert_eq!(
            InviteCodeExpiration::resolve_expiration_date(
                current,
                InviteCodeExpiration::OneDay,
                false,
                start
            ),
            current
        );
        assert_eq!(
            InviteCodeExpiration::resolve_expiration_date(
                current,
                InviteCodeExpiration::OneHour,
                true,
                start
            ),
            Some(start + Duration::from_secs(3600))
        );
        assert_eq!(
            InviteCodeExpiration::resolve_expiration_date(
                current,
                InviteCodeExpiration::Never,
                true,
                start
            ),
            None
        );
    }

    #[test]
    fn the_closest_duration_is_picked() {
        let closest = |seconds| InviteCodeExpiration::closest_to(at(seconds), NOW);
        assert_eq!(closest(60), InviteCodeExpiration::ThirtyMinutes);
        assert_eq!(closest(50 * 60), InviteCodeExpiration::OneHour);
        assert_eq!(closest(5 * 3600), InviteCodeExpiration::SixHours);
        assert_eq!(closest(20 * 3600), InviteCodeExpiration::OneDay);
        assert_eq!(closest(30 * 86_400), InviteCodeExpiration::SevenDays);
        // Expired already: the shortest.
        assert_eq!(
            InviteCodeExpiration::closest_to(NOW, at(3600)),
            InviteCodeExpiration::ThirtyMinutes
        );
    }
}
