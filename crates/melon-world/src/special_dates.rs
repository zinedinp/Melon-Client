//! Holidays the client changes its looks for (vanilla `SpecialDates`).

use chrono::Datelike;

/// `SpecialDates.isExtendedChristmas`: today is the 24th, 25th or 26th of December.
#[must_use]
pub fn is_extended_christmas() -> bool {
    let today = chrono::Local::now();
    extended_christmas(today.month(), today.day())
}

fn extended_christmas(month: u32, day: u32) -> bool {
    month == 12 && (24..=26).contains(&day)
}

#[cfg(test)]
mod tests {
    #[test]
    fn christmas_lasts_three_days() {
        let days = [(12, 23), (12, 24), (12, 26), (12, 27), (1, 25)];
        let hits = days.map(|(m, d)| super::extended_christmas(m, d));
        assert_eq!(hits, [false, true, true, false, false]);
    }
}
