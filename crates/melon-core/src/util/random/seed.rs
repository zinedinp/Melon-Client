//! The seeds vanilla feeds its randoms.

use std::sync::atomic::{AtomicI64, Ordering};

use miraculix::cast::Cast;

/// `RandomSupport.SEED_UNIQUIFIER`'s start.
const UNIQUIFIER_START: i64 = 8_682_522_807_148_012;

/// `RandomSupport.SEED_UNIQUIFIER`'s step.
const UNIQUIFIER_STEP: i64 = 1_181_783_497_276_652_981;

static UNIQUIFIER: AtomicI64 = AtomicI64::new(UNIQUIFIER_START);

/// `RandomSupport.generateUniqueSeed`: a new seed on every call.
#[must_use]
pub fn unique_seed() -> i64 {
    let previous = UNIQUIFIER.update(Ordering::Relaxed, Ordering::Relaxed, |current| {
        current.wrapping_mul(UNIQUIFIER_STEP)
    });
    previous.wrapping_mul(UNIQUIFIER_STEP) ^ nano_time()
}

/// `System.nanoTime`: nanoseconds from some fixed point.
fn nano_time() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos().wrapping_as::<i64>())
}

/// `Mth.getSeed`: a block position's seed.
#[must_use]
pub fn block_seed(x: i32, y: i32, z: i32) -> i64 {
    let mut seed = i64::from(x.wrapping_mul(3_129_871))
        ^ i64::from(z).wrapping_mul(116_129_781)
        ^ i64::from(y);
    seed = seed
        .wrapping_mul(seed)
        .wrapping_mul(42_317_861)
        .wrapping_add(seed.wrapping_mul(11));
    seed >> 16
}

/// `WeatherEffectRenderer`'s column seed: `x * x * 3121 + x * 45238971 ^
/// z * z * 418711 + z * 13761` as Java ints.
#[must_use]
pub fn column_seed(x: i32, z: i32) -> i64 {
    let left = x
        .wrapping_mul(x)
        .wrapping_mul(3121)
        .wrapping_add(x.wrapping_mul(45_238_971));
    let right = z
        .wrapping_mul(z)
        .wrapping_mul(418_711)
        .wrapping_add(z.wrapping_mul(13_761));
    i64::from(left ^ right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_keeps_its_vanilla_seed() {
        let left = 3 * 3 * 3121 + 3 * 45_238_971;
        let right = 5 * 5 * 418_711 + 5 * 13_761;
        assert_eq!(column_seed(3, 5), i64::from(left ^ right));
    }

    #[test]
    fn unique_seeds_differ() {
        assert_ne!(unique_seed(), unique_seed());
    }
}
