//! The `x86_64` halves of the math kernels: [`bytes`] (SSE2, SSSE3, AVX2,
//! AVX-512 VBMI) and each kernel's `target_feature` bodies, one file per
//! kernel.

pub mod bytes;
