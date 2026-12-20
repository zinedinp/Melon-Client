//! Shader packs: the OptiFine/Iris format (`shaders/` with `gbuffers_*`,
//! `composite*`, `shaders.properties`) read from a folder or a zip,
//! preprocessed and, in later stages, translated to Vulkan.
//!
//! Written from the format's public documentation (shaders.properties)
//! and the GLSL specification, not from any loader's code.

pub mod biomes;
pub mod blocks;
pub mod cache;
pub mod compile;
pub mod dimension;
pub mod discover;
pub mod expr;
pub mod glsl;
pub mod ir;
pub mod load;
pub mod macros;
pub mod menu;
pub mod optifine;
pub mod options;
pub mod pack;
pub mod properties;
pub mod report;
pub mod source;

/// `MC_VERSION` for 26.4.1. The documented encoding (`1.21.0` → `12100`)
/// has no rule for year versions; Melon takes major·10000 + minor·100 +
/// patch, above every 1.x value as packs compare it.
pub(crate) const MC_VERSION: i64 = 26_04_01;
