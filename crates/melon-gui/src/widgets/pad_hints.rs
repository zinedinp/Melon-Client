//! What a controller's buttons do right now, along the bottom left as on the old
//! console editions: each button's glyph from the set of the controller in hand
//! ([`crate::pad_glyphs`]), then what it does.

use crate::widgets::Ui;

/// From the left edge to the first glyph.
const LEFT: f32 = 6.0;
/// From the bottom edge to the glyphs' bottom: over the title screen's version line.
const BOTTOM: f32 = 12.0;
/// Between a glyph and its text, and between two hints.
const TEXT_GAP: f32 = 3.0;
const HINT_GAP: f32 = 9.0;

/// One hint: its buttons (`south`, `left_shoulder`, ...) and the translation key of
/// what they do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadHint {
    pub buttons: [Option<&'static str>; 2],
    pub text: &'static str,
}

impl PadHint {
    #[must_use]
    pub const fn new(button: &'static str, text: &'static str) -> Self {
        Self {
            buttons: [Some(button), None],
            text,
        }
    }

    /// A hint for two buttons doing one thing (the bumpers).
    #[must_use]
    pub const fn pair(first: &'static str, second: &'static str, text: &'static str) -> Self {
        Self {
            buttons: [Some(first), Some(second)],
            text,
        }
    }
}

/// Draws `hints` left to right; nothing while no controller's glyphs show. A hint
/// none of whose buttons the set has a glyph for is left out.
pub fn draw(ui: &mut Ui, hints: &[Option<PadHint>]) {
    let assets = ui.assets;
    let glyphs = &assets.pad_glyphs;
    let Some(set) = glyphs.active.as_deref() else {
        return;
    };
    let bottom = ui.height - BOTTOM;
    let mut x = LEFT;
    for hint in hints.iter().flatten() {
        let mut drawn = false;
        for button in hint.buttons.iter().flatten() {
            let Some(glyph) = glyphs.hint(set, button) else {
                continue;
            };
            let y = (bottom - glyph.height).round();
            glyph
                .sprite
                .draw(ui.draw_list, x, y, glyph.width, glyph.height);
            x += glyph.width + 1.0;
            drawn = true;
        }
        if !drawn {
            continue;
        }
        let text = ui.tr(hint.text);
        x += TEXT_GAP - 1.0;
        x += ui.text(text, x, bottom - 11.0, [1.0; 4]) + HINT_GAP;
    }
}
