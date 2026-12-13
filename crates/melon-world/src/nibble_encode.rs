//! One light level per block packed into a 16³ layer's nibbles, many at a
//! time: [`crate::nibble_decode`] undone, even index in the low nibble,
//! odd in the high, as [`crate::chunk::LightSection::get`] reads. A plain
//! loop the compiler vectorizes under each tier's `target_feature`, the
//! bodies for `x86_64` in `x86/` beside this file.

use crate::chunk::LIGHT_NIBBLES;
use crate::section::BLOCKS_PER_SECTION;
use melon_core::math::simd::{self, ByteTier};
#[cfg(any(
    target_arch = "x86_64",
    all(target_arch = "aarch64", target_endian = "little")
))]
use miraculix::cast::Cast;

/// One level per block (`0..16`) to packed nibbles (`LIGHT_NIBBLES` bytes).
pub fn pack(levels: &[u8; BLOCKS_PER_SECTION], out: &mut [u8; LIGHT_NIBBLES]) {
    pack_on(simd::byte_tier(), levels, out);
}

/// [`pack`] on `tier`, for the tests to try each.
pub(crate) fn pack_on(
    tier: ByteTier,
    levels: &[u8; BLOCKS_PER_SECTION],
    out: &mut [u8; LIGHT_NIBBLES],
) {
    match tier {
        #[cfg(target_arch = "x86_64")]
        ByteTier::Avx512Vbmi(b) => super::x86::nibble_encode::pack_vbmi(b, levels, out),
        #[cfg(target_arch = "x86_64")]
        ByteTier::Avx2(b) => super::x86::nibble_encode::pack_avx2(b, levels, out),
        #[cfg(target_arch = "x86_64")]
        ByteTier::Ssse3(b) => super::x86::nibble_encode::pack_ssse3(b, levels, out),
        #[cfg(target_arch = "x86_64")]
        ByteTier::Sse2(_) => super::x86::nibble_encode::pack_sse2(levels, out),
        // Neon is every AArch64's baseline: no `target_feature` body needed.
        #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
        ByteTier::Neon(_) => pack_with(levels, out),
        ByteTier::Scalar => pack_scalar(levels, out),
    }
}

fn pack_scalar(levels: &[u8; BLOCKS_PER_SECTION], out: &mut [u8; LIGHT_NIBBLES]) {
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = (levels[2 * i] & 15) | (levels[2 * i + 1] & 15) << 4;
    }
}

/// [`pack`]'s loop: two levels as one little-endian word, `0x0h0l` to
/// `0xhl` by a shift, an or and a narrowing the compiler turns into packs.
#[cfg(any(
    target_arch = "x86_64",
    all(target_arch = "aarch64", target_endian = "little")
))]
#[inline]
pub(super) fn pack_with(levels: &[u8; BLOCKS_PER_SECTION], out: &mut [u8; LIGHT_NIBBLES]) {
    for (byte, pair) in out.iter_mut().zip(levels.as_chunks::<2>().0) {
        let word = u16::from_le_bytes(*pair) & 0x0F0F;
        *byte = (word | word >> 4).wrapping_as::<u8>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nibble_decode::unpack_on;
    use melon_core::util::random::xorshift::XorShift;
    use miraculix::cast::Cast;

    #[test]
    fn every_tier_packs_what_unpacking_gave() {
        let mut noise = XorShift(0x9E37_79B9_7F4A_7C15);
        for _ in 0..8 {
            let mut packed = [0u8; LIGHT_NIBBLES];
            for byte in &mut packed {
                *byte = noise.next_u64().wrapping_as::<u8>();
            }
            let mut levels = [0u8; BLOCKS_PER_SECTION];
            unpack_on(ByteTier::Scalar, &packed, &mut levels);
            for tier in ByteTier::available() {
                let mut out = [0x55u8; LIGHT_NIBBLES];
                pack_on(tier, &levels, &mut out);
                assert!(out == packed, "{}", tier.name());
            }
        }
    }
}
