//! The OptiFine/Iris format's front end: its programs, their directives,
//! and the translation of their GLSL to Vulkan's.

pub mod builtins;
pub mod decl;
pub mod directives;
pub mod flip;
pub mod prelude;
pub mod programs;
pub mod samplers;
pub mod translate;
