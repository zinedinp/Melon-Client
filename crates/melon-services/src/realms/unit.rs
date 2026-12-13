//! `com.mojang.realmsclient.Unit`: byte sizes for people.

use miraculix::cast::Cast;

/// `Unit`: bytes, kibibytes, mebibytes, gibibytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Unit {
    /// `B`.
    B,
    /// `KB` (1024 bytes).
    Kb,
    /// `MB`.
    Mb,
    /// `GB`.
    Gb,
}

const BASE_UNIT: f64 = 1024.0;

/// `(int)(Math.log(bytes) / Math.log(1024))`.
fn exponent(bytes: u64) -> u32 {
    (bytes.nearest_as::<f64>().ln() / BASE_UNIT.ln()).saturating_as::<u32>()
}

impl Unit {
    /// The unit's name (`name()`).
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::B => "B",
            Self::Kb => "KB",
            Self::Mb => "MB",
            Self::Gb => "GB",
        }
    }

    fn ordinal(self) -> i32 {
        match self {
            Self::B => 0,
            Self::Kb => 1,
            Self::Mb => 2,
            Self::Gb => 3,
        }
    }

    /// `getLargest`: the biggest unit below `bytes`, at most gibibytes.
    #[must_use]
    pub fn largest(bytes: u64) -> Self {
        if bytes < 1024 {
            return Self::B;
        }
        match exponent(bytes) {
            1 => Self::Kb,
            2 => Self::Mb,
            _ => Self::Gb,
        }
    }

    /// `convertTo`.
    #[must_use]
    pub fn convert(bytes: u64, unit: Self) -> f64 {
        let bytes = bytes.nearest_as::<f64>();
        if unit == Self::B {
            bytes
        } else {
            bytes / BASE_UNIT.powi(unit.ordinal())
        }
    }

    /// `humanReadable(bytes)`: `512 B`, `1.5 KB`, … up to exabytes.
    #[must_use]
    pub fn human_readable(bytes: u64) -> String {
        if bytes < 1024 {
            return format!("{bytes} B");
        }
        let exp = exponent(bytes).clamp(1, 6);
        let prefix = ["K", "M", "G", "T", "P", "E"][(exp - 1).saturating_as::<usize>()];
        format!(
            "{:.1} {prefix}B",
            bytes.nearest_as::<f64>() / BASE_UNIT.powi(exp.saturating_as::<i32>())
        )
    }

    /// `humanReadable(bytes, unit)`: one decimal for gibibytes, none otherwise.
    #[must_use]
    pub fn human_readable_in(bytes: u64, unit: Self) -> String {
        let value = Self::convert(bytes, unit);
        if unit == Self::Gb {
            format!("{value:.1} {}", unit.name())
        } else {
            format!("{value:.0} {}", unit.name())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(Unit::largest(10), Unit::B);
        assert_eq!(Unit::largest(2048), Unit::Kb);
        assert_eq!(Unit::largest(5 << 20), Unit::Mb);
        assert_eq!(Unit::largest(5_368_709_120), Unit::Gb);
        assert_eq!(Unit::largest(u64::MAX), Unit::Gb);
        assert_eq!(Unit::human_readable(512), "512 B");
        assert_eq!(Unit::human_readable(1536), "1.5 KB");
        assert_eq!(Unit::human_readable(5_368_709_120), "5.0 GB");
        assert_eq!(Unit::human_readable_in(5_368_709_120, Unit::Gb), "5.0 GB");
        assert_eq!(Unit::human_readable_in(3 << 20, Unit::Mb), "3 MB");
    }
}
