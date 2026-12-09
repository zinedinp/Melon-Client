//! [`crate::nibble_encode`]'s loop under SSE2, SSSE3, AVX2 and AVX-512
//! VBMI: one body each, the same loop compiled for each.

use miraculix::x86::bundles::V4Vbmi;
use miraculix::x86::ops::avx::avx2::Avx2;
use miraculix::x86::ops::sse::ssse3::Ssse3;

use crate::chunk::LIGHT_NIBBLES;
use crate::nibble_encode::pack_with;
use crate::section::BLOCKS_PER_SECTION;
use melon_core::math::x86::bytes::{Avx2Bytes, Ssse3Bytes, VbmiBytes};

/// The `x86_64` baseline needs no `target_feature`; out of line as the others.
#[inline(never)]
pub(crate) fn pack_sse2(levels: &[u8; BLOCKS_PER_SECTION], out: &mut [u8; LIGHT_NIBBLES]) {
    pack_with(levels, out);
}

pub(crate) fn pack_ssse3(
    b: Ssse3Bytes,
    levels: &[u8; BLOCKS_PER_SECTION],
    out: &mut [u8; LIGHT_NIBBLES],
) {
    pack_ssse3_body(b.proof(), levels, out);
}

miraculix::ssse3_fn! {
    fn pack_ssse3_body(
        _proof: Ssse3,
        levels: &[u8; BLOCKS_PER_SECTION],
        out: &mut [u8; LIGHT_NIBBLES],
    ) {
        pack_with(levels, out);
    }
}

pub(crate) fn pack_avx2(
    b: Avx2Bytes,
    levels: &[u8; BLOCKS_PER_SECTION],
    out: &mut [u8; LIGHT_NIBBLES],
) {
    pack_avx2_body(b.proof(), levels, out);
}

miraculix::avx2_fn! {
    fn pack_avx2_body(
        _proof: Avx2,
        levels: &[u8; BLOCKS_PER_SECTION],
        out: &mut [u8; LIGHT_NIBBLES],
    ) {
        pack_with(levels, out);
    }
}

pub(crate) fn pack_vbmi(
    b: VbmiBytes,
    levels: &[u8; BLOCKS_PER_SECTION],
    out: &mut [u8; LIGHT_NIBBLES],
) {
    pack_vbmi_body(b.proof(), levels, out);
}

miraculix::avx512_v4_vbmi_fn! {
    fn pack_vbmi_body(
        _proof: V4Vbmi,
        levels: &[u8; BLOCKS_PER_SECTION],
        out: &mut [u8; LIGHT_NIBBLES],
    ) {
        pack_with(levels, out);
    }
}
