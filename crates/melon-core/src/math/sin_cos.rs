//! Sines and cosines of many angles at once, each bit for bit
//! [`sin_cos_exact`](crate::math::angle::sin_cos_exact)'s (`(float)
//! Math.sin`), through `miraculix::circle`: its `f32` kernels work in
//! doubles and round once, correctly rounded for every float and the same
//! bits on every tier. Those are `sin_cos_exact`'s for all 2^32 floats,
//! checked when the kernels moved there.

use miraculix::circle::Angle;

/// `sin[i], cos[i]` of `angles[i]` in radians, on the `reduce` tier
/// `MELON_SIMD` allows. A short last step is masked, so no padding is
/// needed.
///
/// # Panics
///
/// When the three slices differ in length.
pub fn sin_cos(angles: &[f32], sin: &mut [f32], cos: &mut [f32]) {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    sin_cos_on(super::slices::reduce_tier(), angles, sin, cos);
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    miraculix::circle::sin_cos_f32(angles, Angle::Radians, sin, cos);
}

/// [`sin_cos`] on `tier`, for the tests to try each.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn sin_cos_on(tier: super::slices::ReduceTier, angles: &[f32], sin: &mut [f32], cos: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    miraculix::x86::reduce::sin_cos_f32_with(tier, angles, Angle::Radians, sin, cos);
    #[cfg(target_arch = "aarch64")]
    miraculix::aarch64::reduce::sin_cos_f32_with(tier, angles, Angle::Radians, sin, cos);
}

#[cfg(test)]
mod tests {
    use crate::math::angle::{HALF_PI, PI, sin_cos_exact};
    use miraculix::cast::Cast;

    /// A way to fill sines and cosines.
    type Run<'a> = &'a dyn Fn(&[f32], &mut [f32], &mut [f32]);

    /// Every tier the CPU has gives every angle `sin_cos_exact`'s bits,
    /// odd lengths and the far and NaN ones included.
    #[test]
    fn every_tier_gives_sin_cos_exacts_bits() {
        let mut angles: Vec<f32> = (0..200_003u32)
            .map(|k| (k.nearest_as::<f32>() * 0.618_034 - 60_000.0) * 0.013)
            .collect();
        angles.extend([
            0.0,
            -0.0,
            HALF_PI,
            -PI,
            f32::NAN,
            5.0e5,
            -3.0e7,
            f32::INFINITY,
        ]);
        let check = |name: &str, run: Run<'_>| {
            for len in [angles.len(), 1, 3, 5, 7, 9, 17] {
                let angles = &angles[angles.len() - len..];
                let (mut sin, mut cos) = (vec![0.0; len], vec![0.0; len]);
                run(angles, &mut sin, &mut cos);
                for (i, &x) in angles.iter().enumerate() {
                    let (s, c) = sin_cos_exact(x);
                    let same =
                        |a: f32, b: f32| a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan();
                    assert!(
                        same(sin[i], s) && same(cos[i], c),
                        "{name}: {x}: {} {} vs {s} {c}",
                        sin[i],
                        cos[i]
                    );
                }
            }
        };
        check("portable", &|a, s, c| {
            miraculix::circle::sin_cos_f32(a, miraculix::circle::Angle::Radians, s, c);
        });
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        {
            let tiers = super::super::slices::reduce_tiers();
            #[cfg(target_arch = "x86_64")]
            assert!(tiers.len() >= 2, "x86_64 always has SSE2");
            for (tier, rank) in tiers {
                check(&format!("rank {rank}"), &|a, s, c| {
                    super::sin_cos_on(tier, a, s, c)
                });
            }
        }
    }
}
