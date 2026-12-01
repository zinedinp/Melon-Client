//! [`crate::sort_state`]'s lanes on `x86_64`: SSE four floats a step (every
//! `x86_64` has it, no `target_feature` body needed), AVX eight, its loops
//! inside one `target_feature` body each.

use glam::Vec3;
use miraculix::x86::ops::avx::avx::Avx;
use miraculix::x86::ops::sse::sse::Sse;

use crate::sort_state::{Wide, crossed_wide, distances_wide};

/// Four floats a step on SSE.
#[derive(Clone, Copy)]
pub(crate) struct SseWide(Sse);

impl SseWide {
    pub(crate) fn new() -> Option<Self> {
        Sse::from_features(miraculix::x86::detect_features()).map(Self)
    }
}

impl Wide for SseWide {
    const N: usize = 4;
    type V = [f32; 4];
    #[inline(always)]
    fn load(self, src: &[f32]) -> Self::V {
        [src[0], src[1], src[2], src[3]]
    }
    #[inline(always)]
    fn splat(self, v: f32) -> Self::V {
        [v; 4]
    }
    #[inline(always)]
    fn store(self, v: Self::V, dst: &mut [f32]) {
        dst[..4].copy_from_slice(&v);
    }
    #[inline(always)]
    fn add(self, a: Self::V, b: Self::V) -> Self::V {
        self.0.add_f32x4(a, b)
    }
    #[inline(always)]
    fn sub(self, a: Self::V, b: Self::V) -> Self::V {
        self.0.sub_f32x4(a, b)
    }
    #[inline(always)]
    fn mul(self, a: Self::V, b: Self::V) -> Self::V {
        self.0.mul_f32x4(a, b)
    }
    #[inline(always)]
    fn any_lt(self, a: Self::V, b: Self::V) -> bool {
        self.0.movemask_f32x4(self.0.cmplt_f32x4(a, b)) != 0
    }
}

/// Eight floats a step on AVX.
#[derive(Clone, Copy)]
pub(crate) struct AvxWide(Avx);

impl AvxWide {
    pub(crate) fn new() -> Option<Self> {
        Avx::from_features(miraculix::x86::detect_features()).map(Self)
    }
}

impl Wide for AvxWide {
    const N: usize = 8;
    type V = [f32; 8];
    #[inline(always)]
    fn load(self, src: &[f32]) -> Self::V {
        std::array::from_fn(|i| src[i])
    }
    #[inline(always)]
    fn splat(self, v: f32) -> Self::V {
        [v; 8]
    }
    #[inline(always)]
    fn store(self, v: Self::V, dst: &mut [f32]) {
        dst[..8].copy_from_slice(&v);
    }
    #[inline(always)]
    fn add(self, a: Self::V, b: Self::V) -> Self::V {
        self.0.add_f32x8(a, b)
    }
    #[inline(always)]
    fn sub(self, a: Self::V, b: Self::V) -> Self::V {
        self.0.sub_f32x8(a, b)
    }
    #[inline(always)]
    fn mul(self, a: Self::V, b: Self::V) -> Self::V {
        self.0.mul_f32x8(a, b)
    }
    #[inline(always)]
    fn any_lt(self, a: Self::V, b: Self::V) -> bool {
        self.0.movemask_f32x8(self.0.cmplt_f32x8(a, b)) != 0
    }
}

pub(crate) fn distances_avx(w: AvxWide, axes: [&[f32]; 3], eye: Vec3, out: &mut [f32]) {
    distances_body(w.0, w, axes, eye, out);
}

miraculix::avx_fn! {
    fn distances_body(_proof: Avx, w: AvxWide, axes: [&[f32]; 3], eye: Vec3, out: &mut [f32]) {
        distances_wide(w, axes, eye, out);
    }
}

pub(crate) fn crossed_avx(w: AvxWide, axes: [&[f32]; 3], from: Vec3, eye: Vec3) -> bool {
    crossed_body(w.0, w, axes, from, eye)
}

miraculix::avx_fn! {
    fn crossed_body(_proof: Avx, w: AvxWide, axes: [&[f32]; 3], from: Vec3, eye: Vec3) -> bool {
        crossed_wide(w, axes, from, eye)
    }
}
