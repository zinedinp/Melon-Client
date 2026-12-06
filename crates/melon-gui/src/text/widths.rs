//! The default font's advances as a plain table, for measuring text off
//! the main thread (client mods); characters it lacks are reported so the
//! main thread can add them.

use rustc_hash::FxHashMap;

use super::font::Font;
use super::{Format, StyledText};

/// Advance and bold offset by character.
#[derive(Clone, Default)]
pub struct WidthTable {
    advances: FxHashMap<char, (f32, f32)>,
}

impl WidthTable {
    /// Every glyph the default font's bitmaps have.
    #[must_use]
    pub fn of(font: &Font) -> Self {
        Self {
            advances: font.bitmap_advances().collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.advances.is_empty()
    }

    /// Adds `chars` as `font` measures them (Unifont's made on use).
    pub fn add(&mut self, font: &Font, chars: impl IntoIterator<Item = char>) {
        for c in chars {
            let bold = font.glyph_in(None, c).map_or(1.0, |g| g.bold);
            self.advances.insert(c, (font.advance(c), bold));
        }
    }

    /// `Font.width` of `text` with its `§` codes; characters not in the
    /// table count 0 and go to `missing`.
    #[must_use]
    pub fn width(&self, text: &str, missing: &mut Vec<char>) -> f32 {
        let styled = StyledText::formatted(text);
        let mut width = 0.0;
        for span in &styled.spans {
            let bold = span.style.formats.on(Format::Bold);
            for c in span.text.chars() {
                match self.advances.get(&c) {
                    Some(&(advance, offset)) => width += advance + if bold { offset } else { 0.0 },
                    None => missing.push(c),
                }
            }
        }
        width
    }
}
