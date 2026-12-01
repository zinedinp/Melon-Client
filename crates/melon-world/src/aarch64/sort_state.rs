//! [`crate::sort_state`]'s lanes on AArch64: Neon four floats a step
//! (every AArch64 has it, no `target_feature` body needed).

use miraculix::aarch64::ops::neon::neon::Neon;

use crate::sort_state::Wide;

#[derive(Clone, Copy)]
pub(crate) struct NeonWide(Neon);

impl NeonWide {
    pub fn new() -> Option<Self> {
        Neon::from_features(miraculix::aarch64::detect_features()).map(Self)
    }
}

impl Wide for NeonWide {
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
        self.0.maxv_u32x4(self.0.cmplt_f32x4(a, b)) != 0
    }
}
