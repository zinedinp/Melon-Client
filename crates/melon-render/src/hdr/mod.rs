//! The HDR output: its settings and what it reports of the display, the
//! pass that codes the frame for it, and the way to the window for an API
//! that has one ([`screen::HdrOutput`]).

pub mod output;
pub mod pass;
pub mod screen;
#[cfg(feature = "hdr")]
pub mod stats;
