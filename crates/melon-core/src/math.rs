//! Vanilla `Mth` and `SectionPos` helpers.

use miraculix::cast::Cast;

pub mod angle;
pub mod bytes;
pub mod euler;
pub mod radix;
pub mod simd;
pub mod sin_cos;
pub mod slices;

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "x86_64")]
pub mod x86;

pub use std::f32::consts::FRAC_1_SQRT_2;
pub use std::f32::consts::SQRT_2;

pub use angle::{DEG_TO_RAD, RAD_TO_DEG, cos, sin, sin_cos_deg as sin_cos_degrees, wrap_degrees};

/// `f64` to the nearest `f32`, as Java's `(float)`: for `const` code, where
/// `miraculix::cast`'s methods can't run.
#[must_use]
pub const fn narrow(x: f64) -> f32 {
    x as f32
}

/// Vanilla's packed `0xAARRGGBB` colours (`ARGB`, the ints the decomp
/// spells colours as) as `0..1` channels, red first.
#[must_use]
pub const fn argb(color: u32) -> [f32; 4] {
    const fn channel(color: u32, shift: u32) -> f32 {
        color.to_le_bytes()[(shift / 8) as usize] as f32 / 255.0
    }
    [
        channel(color, 16),
        channel(color, 8),
        channel(color, 0),
        channel(color, 24),
    ]
}

/// `ARGB.setBrightness`: `color` with its HSB brightness replaced, in vanilla's float steps.
#[must_use]
pub fn set_brightness(color: u32, brightness: f32) -> u32 {
    let [blue, green, red, alpha] = color.to_le_bytes();
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    // `Math.round(float)`.
    let channel = |value: f32| {
        (f64::from(value * 255.0) + 0.5)
            .floor()
            .saturating_as::<u8>()
    };
    let full = channel(brightness);
    if max == min {
        return u32::from_le_bytes([full, full, full, alpha]);
    }
    let range = f32::from(max - min);
    let saturation = range / f32::from(max);
    let constant = |value: u8| f32::from(max - value) / range;
    let mut hue = if red == max {
        constant(blue) - constant(green)
    } else if green == max {
        2.0 + constant(red) - constant(blue)
    } else {
        4.0 + constant(green) - constant(red)
    } / 6.0;
    if hue < 0.0 {
        hue += 1.0;
    }
    let segment = (hue - hue.floor()) * 6.0;
    let offset = segment - segment.floor();
    let primary = channel(brightness * (1.0 - saturation));
    let secondary = channel(brightness * (1.0 - saturation * offset));
    let tertiary = channel(brightness * (1.0 - saturation * (1.0 - offset)));
    let [red, green, blue] = match segment.saturating_as::<u8>() {
        0 => [full, tertiary, primary],
        1 => [secondary, full, primary],
        2 => [primary, full, tertiary],
        3 => [primary, secondary, full],
        4 => [tertiary, primary, full],
        _ => [full, primary, secondary],
    };
    u32::from_le_bytes([blue, green, red, alpha])
}

/// Blocks along each side of a section (`SectionPos.SECTION_SIZE`).
pub const SECTION_SIZE: i32 = 16;

/// `SectionPos.blockToSectionCoord`.
#[inline]
#[must_use]
pub const fn section_coord(block: i32) -> i32 {
    block >> 4
}

/// `SectionPos.sectionRelative`.
#[inline]
#[must_use]
pub const fn section_relative(block: i32) -> i32 {
    block & 15
}

/// `SectionPos.sectionToBlockCoord`: a section's lowest block coordinate.
#[inline]
#[must_use]
pub const fn section_to_block(section: i32) -> i32 {
    section << 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argb_unpacks_vanillas_colours() {
        assert_eq!(argb(0xFF00_00FF), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(argb(0xFFFF_0000), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(argb(0x8000_0000)[3], 128.0 / 255.0);
    }

    /// The hash is of what `ARGB.setBrightness` of the 26.4.1 jar returns for the same colours.
    #[test]
    fn brightness_is_vanillas_to_the_bit() {
        let hash = (0..1 << 24)
            .step_by(7)
            .fold(0xCBF2_9CE4_8422_2325_u64, |hash, rgb| {
                (hash ^ u64::from(set_brightness(0xFF00_0000 | rgb, 0.9)))
                    .wrapping_mul(0x100_0000_01B3)
            });
        assert_eq!(hash, 0xDF5F_AA7B_7A6B_BDEA);
    }

    #[test]
    fn wraps_and_splits_coordinates() {
        assert_eq!(section_coord(-1), -1);
        assert_eq!(section_relative(-1), 15);
        assert_eq!(section_coord(31), 1);
        assert_eq!(section_to_block(-2), -32);
    }
}

/// Hashes chunk coordinates with one rotate, xor and multiply per `i32`
#[derive(Default, Clone, Copy)]
pub struct ChunkHasher(u64);

impl ChunkHasher {
    const K: u64 = 0xf135_7aea_2e62_a9c5;

    #[inline]
    fn add(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(Self::K);
    }
}

impl std::hash::Hasher for ChunkHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.add(u64::from(byte));
        }
    }

    #[inline]
    fn write_i32(&mut self, n: i32) {
        self.add(u64::from(n.wrapping_as::<u32>()));
    }
}

pub type ChunkHash = std::hash::BuildHasherDefault<ChunkHasher>;
/// A map keyed by chunk `(x, z)`.
pub type ChunkMap<V> = std::collections::HashMap<(i32, i32), V, ChunkHash>;
/// A map keyed by section `(x, y, z)`, `y` counted from the world's bottom.
pub type SectionMap<V> = std::collections::HashMap<(i32, i32, i32), V, ChunkHash>;
/// A set of sections `(x, y, z)`.
pub type SectionSet = std::collections::HashSet<(i32, i32, i32), ChunkHash>;
