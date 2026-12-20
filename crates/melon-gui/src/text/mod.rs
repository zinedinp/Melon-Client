//! Styled text: the model is melon-assets' [`melon_assets::text`]; here are
//! the fonts that draw it and its layout.

pub mod font;
mod layout;
pub mod objects;
pub mod splash;
pub mod widths;

pub use layout::{TextPaint, draw, draw_outline, is_active, style_at, width, wrap, wrap_marked};
pub use melon_assets::text::*;
