//! A keyboard on screen for a controller, as the old console editions had one: the
//! d-pad goes over its keys, the confirm button types the one it is on. It shows
//! while a text field the controller chose takes what is typed.

use crate::nav::Direction;
use crate::widgets::{Rect, Ui};
use miraculix::cast::Cast;

/// The keys of a row, and the rows of letters.
const COLUMNS: usize = 10;
const ROWS: usize = 4;
/// The row under the letters: shift, symbols, space, backspace and done, each two
/// keys wide.
const SPECIAL_ROW: usize = ROWS;

/// A key's size and the gap to the next, the panel's rim, and how far the panel
/// stays off the screen's edge (the button hints go under it).
const KEY: f32 = 16.0;
const GAP: f32 = 2.0;
const RIM: f32 = 4.0;
const TOP: f32 = 8.0;
const BOTTOM: f32 = 28.0;

const PANEL_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.8];
const KEY_COLOR: [f32; 4] = [0.25, 0.25, 0.25, 0.9];
const FOCUS_KEY_COLOR: [f32; 4] = [0.5, 0.5, 0.5, 0.95];
/// The label of the key the controller is on, the old console editions' yellow.
const FOCUS_COLOR: [f32; 4] = [1.0, 1.0, 0.33, 1.0];

/// The letters, the capitals, and the symbols with the German letters.
const LAYERS: [[&str; ROWS]; 3] = [
    ["1234567890", "qwertyuiop", "asdfghjkl'", "zxcvbnm,./"],
    ["1234567890", "QWERTYUIOP", "ASDFGHJKL\"", "ZXCVBNM;:?"],
    [
        "@#$%&*()_+",
        "-=\\[]{}<>|",
        "\u{e4}\u{f6}\u{fc}\u{df}\u{c4}\u{d6}\u{dc}~^`",
        "!?'\":;,./ ",
    ],
];

/// Which keys show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Lower,
    Upper,
    Symbols,
}

impl Layer {
    const fn rows(self) -> &'static [&'static str; ROWS] {
        match self {
            Self::Lower => &LAYERS[0],
            Self::Upper => &LAYERS[1],
            Self::Symbols => &LAYERS[2],
        }
    }
}

/// The keys of the bottom row, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Special {
    Shift,
    Symbols,
    Space,
    Backspace,
    Done,
}

impl Special {
    const ALL: [Self; COLUMNS / 2] = [
        Self::Shift,
        Self::Symbols,
        Self::Space,
        Self::Backspace,
        Self::Done,
    ];
}

/// What a key typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyPress {
    Char(char),
    Backspace,
    /// The field is done with: the keyboard goes.
    Done,
    /// The keys changed (shift, symbols); nothing for the field.
    Layer,
}

/// The keyboard: which keys show and which one the controller is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadKeyboard {
    layer: Layer,
    row: usize,
    column: usize,
    /// At the top of the screen, the field being in its lower half.
    top: bool,
}

impl PadKeyboard {
    /// A keyboard at the top of the screen (`top`) or at its bottom, wherever the
    /// field is not, the controller on the first letter.
    #[must_use]
    pub const fn new(top: bool) -> Self {
        Self {
            layer: Layer::Lower,
            row: 1,
            column: 0,
            top,
        }
    }

    /// The d-pad: to the next key that way, around at the edges.
    pub fn arrow(&mut self, dir: Direction) {
        // The bottom row's keys are two wide.
        let wide = self.row == SPECIAL_ROW;
        let step = if wide { 2 } else { 1 };
        match dir {
            Direction::Up => self.row = (self.row + SPECIAL_ROW) % (SPECIAL_ROW + 1),
            Direction::Down => self.row = (self.row + 1) % (SPECIAL_ROW + 1),
            Direction::Left => self.column = (self.column + COLUMNS - step) % COLUMNS,
            Direction::Right => self.column = (self.column + step) % COLUMNS,
        }
        if wide && self.row == SPECIAL_ROW {
            self.column -= self.column % 2;
        }
    }

    /// The confirm button on the key the controller is on.
    pub fn press(&mut self) -> KeyPress {
        if self.row < SPECIAL_ROW {
            return self.layer.rows()[self.row]
                .chars()
                .nth(self.column)
                .map_or(KeyPress::Layer, KeyPress::Char);
        }
        match Special::ALL[self.column / 2] {
            Special::Shift => {
                self.layer = match self.layer {
                    Layer::Lower => Layer::Upper,
                    Layer::Upper | Layer::Symbols => Layer::Lower,
                };
                KeyPress::Layer
            }
            Special::Symbols => {
                self.layer = match self.layer {
                    Layer::Symbols => Layer::Lower,
                    Layer::Lower | Layer::Upper => Layer::Symbols,
                };
                KeyPress::Layer
            }
            Special::Space => KeyPress::Char(' '),
            Special::Backspace => KeyPress::Backspace,
            Special::Done => KeyPress::Done,
        }
    }

    /// Draws the panel and its keys.
    pub fn draw(&self, ui: &mut Ui) {
        let pitch = KEY + GAP;
        let columns = COLUMNS.nearest_as::<f32>();
        let rows = (SPECIAL_ROW + 1).nearest_as::<f32>();
        let (w, h) = (
            columns * pitch - GAP + 2.0 * RIM,
            rows * pitch - GAP + 2.0 * RIM,
        );
        let x = ((ui.width - w) / 2.0).round();
        let y = if self.top {
            TOP
        } else {
            (ui.height - h - BOTTOM).max(TOP)
        };
        ui.fill(Rect::new(x, y, w, h), PANEL_COLOR);
        let (left, mut key_y) = (x + RIM, y + RIM);
        for (row, keys) in self.layer.rows().iter().enumerate() {
            let mut key_x = left;
            for (column, key) in keys.chars().enumerate() {
                let focused = (row, column) == (self.row, self.column);
                let mut utf8 = [0; 4];
                let rect = Rect::new(key_x, key_y, KEY, KEY);
                draw_key(ui, rect, key.encode_utf8(&mut utf8), focused);
                key_x += pitch;
            }
            key_y += pitch;
        }
        let mut key_x = left;
        for (index, special) in Special::ALL.into_iter().enumerate() {
            let focused = self.row == SPECIAL_ROW && self.column / 2 == index;
            let label = match special {
                Special::Shift => "Aa",
                Special::Symbols => "#+=",
                Special::Space => ui.tr("melon.controller.hint.space"),
                Special::Backspace => "<-",
                Special::Done => ui.tr("melon.controller.hint.done"),
            };
            let rect = Rect::new(key_x, key_y, 2.0 * KEY + GAP, KEY);
            draw_key(ui, rect, label, focused);
            key_x += 2.0 * pitch;
        }
    }
}

/// One key at `rect`, its label in the middle.
fn draw_key(ui: &mut Ui, rect: Rect, label: &str, focused: bool) {
    let (key, text) = if focused {
        (FOCUS_KEY_COLOR, FOCUS_COLOR)
    } else {
        (KEY_COLOR, [1.0; 4])
    };
    ui.fill(rect, key);
    let x = rect.x + (rect.w - ui.text_width(label)) / 2.0;
    ui.text(label, x.round(), rect.y + (rect.h - 8.0) / 2.0, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_fills_its_rows() {
        for layer in LAYERS {
            for row in layer {
                assert_eq!(row.chars().count(), COLUMNS, "{row}");
            }
        }
    }

    #[test]
    fn the_keys_type_and_the_bottom_row_changes_them() {
        let mut keys = PadKeyboard::new(false);
        assert_eq!(keys.press(), KeyPress::Char('q'));
        keys.arrow(Direction::Left);
        assert_eq!(keys.press(), KeyPress::Char('p'), "around the edge");
        keys.arrow(Direction::Up);
        assert_eq!(keys.press(), KeyPress::Char('0'));
        // Up from the digits is the bottom row, whose keys are two wide.
        keys.arrow(Direction::Up);
        assert_eq!(keys.press(), KeyPress::Done);
        keys.arrow(Direction::Left);
        assert_eq!(keys.press(), KeyPress::Backspace);
        keys.arrow(Direction::Left);
        assert_eq!(keys.press(), KeyPress::Char(' '));
        keys.arrow(Direction::Right);
        keys.arrow(Direction::Right);
        keys.arrow(Direction::Right);
        assert_eq!(keys.press(), KeyPress::Layer, "shift");
        keys.arrow(Direction::Down);
        keys.arrow(Direction::Down);
        assert_eq!(keys.press(), KeyPress::Char('Q'));
        keys.arrow(Direction::Up);
        keys.arrow(Direction::Up);
        keys.arrow(Direction::Right);
        assert_eq!(keys.press(), KeyPress::Layer, "symbols");
        keys.arrow(Direction::Up);
        assert_eq!(keys.press(), KeyPress::Char('\''));
    }
}
