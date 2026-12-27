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

/// While playing: from one line of hints to the next, how many lines fit under
/// the chat, and how far the hints stay off the hotbar (`182` wide, with the
/// offhand slot beside it).
const LINE: f32 = 13.0;
const LINES: usize = 3;
const HOTBAR_HALF: f32 = 91.0 + 34.0;

/// How wide `hint` is drawn in `set`; `None` when the set has no glyph for it.
fn hint_width(ui: &Ui, set: &str, hint: &PadHint) -> Option<f32> {
    let glyphs = &ui.assets.pad_glyphs;
    let buttons: f32 = hint
        .buttons
        .iter()
        .flatten()
        .filter_map(|button| glyphs.hint(set, button))
        .map(|glyph| glyph.width + 1.0)
        .sum();
    (buttons > 0.0).then(|| buttons - 1.0 + TEXT_GAP + ui.text_width(ui.tr(hint.text)))
}

/// Draws `hint` from `x` on the line ending at `bottom`.
fn draw_hint(ui: &mut Ui, set: &str, hint: &PadHint, mut x: f32, bottom: f32) {
    let assets = ui.assets;
    for button in hint.buttons.iter().flatten() {
        let Some(glyph) = assets.pad_glyphs.hint(set, button) else {
            continue;
        };
        let y = (bottom - glyph.height).round();
        glyph
            .sprite
            .draw(ui.draw_list, x.round(), y, glyph.width, glyph.height);
        x += glyph.width + 1.0;
    }
    let text = ui.tr(hint.text);
    ui.text(text, (x + TEXT_GAP - 1.0).round(), bottom - 11.0, [1.0; 4]);
}

/// Draws what the buttons do while playing along the bottom, as the consoles do:
/// `left` from the left edge and `right` up to the right one, each in the room
/// beside the hotbar, on up to three lines under the chat with the first hints on
/// the bottom one. What does not fit is left out, as is a hint without a glyph;
/// nothing shows while no controller's glyphs do.
pub fn draw_beside_hotbar(ui: &mut Ui, left: &[Option<PadHint>], right: &[Option<PadHint>]) {
    let Some(set) = ui.assets.pad_glyphs.active.as_deref() else {
        return;
    };
    let room = ui.width / 2.0 - HOTBAR_HALF - LEFT;
    for (hints, from_right) in [(left, false), (right, true)] {
        let mut hints = hints.iter().flatten().peekable();
        let mut bottom = ui.height - 3.0;
        for _ in 0..LINES {
            // The line's hints: as many as fit, one at least.
            let line = hints.clone();
            let (mut width, mut count) = (0.0, 0_usize);
            while let Some(hint) = hints.peek() {
                let Some(hint_width) = hint_width(ui, set, hint) else {
                    hints.next();
                    continue;
                };
                let longer = width + hint_width + if count > 0 { HINT_GAP } else { 0.0 };
                if count > 0 && longer > room {
                    break;
                }
                (width, count) = (longer, count + 1);
                hints.next();
            }
            if count == 0 {
                break;
            }
            let mut x = if from_right {
                ui.width - LEFT - width
            } else {
                LEFT
            };
            for hint in line {
                if count == 0 {
                    break;
                }
                let Some(hint_width) = hint_width(ui, set, hint) else {
                    continue;
                };
                draw_hint(ui, set, hint, x, bottom);
                x += hint_width + HINT_GAP;
                count -= 1;
            }
            bottom -= LINE;
        }
    }
}

/// Draws `hints` left to right from the bottom left, as the old console editions
/// did; nothing while no controller's glyphs show. A hint none of whose buttons
/// the set has a glyph for is left out.
pub fn draw(ui: &mut Ui, hints: &[Option<PadHint>]) {
    draw_row(ui, hints, false);
}

/// [`draw`] up to the bottom right, as Bedrock has them under an inventory.
pub fn draw_right(ui: &mut Ui, hints: &[Option<PadHint>]) {
    draw_row(ui, hints, true);
}

fn draw_row(ui: &mut Ui, hints: &[Option<PadHint>], from_right: bool) {
    let Some(set) = ui.assets.pad_glyphs.active.as_deref() else {
        return;
    };
    let shown = || {
        hints
            .iter()
            .flatten()
            .filter_map(|hint| Some((hint, hint_width(ui, set, hint)?)))
    };
    let width: f32 = shown().map(|(_, width)| width + HINT_GAP).sum();
    let mut x = if from_right {
        ui.width - LEFT - (width - HINT_GAP).max(0.0)
    } else {
        LEFT
    };
    let bottom = ui.height - BOTTOM;
    for hint in hints.iter().flatten() {
        let Some(hint_width) = hint_width(ui, set, hint) else {
            continue;
        };
        draw_hint(ui, set, hint, x, bottom);
        x += hint_width + HINT_GAP;
    }
}
