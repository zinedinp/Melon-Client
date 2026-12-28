//! A keyboard on screen for a controller, as the consoles have one: the d-pad goes
//! over its keys, the confirm button types the one it is on, and the keys under the
//! letters (shift, symbols, the field's cursor, copy and paste, the layout) each
//! have a button that does the same without going there. It shows while a text
//! field the controller chose takes what is typed.

use crate::nav::Direction;
use crate::widgets::{Rect, Ui};
use melon_settings::input::pad::KeyboardLayout;
use miraculix::cast::Cast;

/// The keys of a row, and the rows of letters.
const COLUMNS: usize = 11;
const ROWS: usize = 4;

/// A key's size and the gap to the next, the panel's rim, and how far the panel
/// stays off the screen's edge (the button hints go under it).
const KEY: f32 = 22.0;
const GAP: f32 = 2.0;
const RIM: f32 = 4.0;
const TOP: f32 = 8.0;
const BOTTOM: f32 = 28.0;
/// The least the panel stays off the bottom edge, over the hints then, to leave a
/// field above it free.
const LEAST_BOTTOM: f32 = 2.0;
/// The room a completing field keeps under it: a line of its completions.
const COMPLETION_ROOM: f32 = 14.0;
/// How high a key's button glyph is drawn, in its top left corner.
const GLYPH: f32 = 9.0;

const PANEL_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.8];
const KEY_COLOR: [f32; 4] = [0.25, 0.25, 0.25, 0.9];
const FOCUS_KEY_COLOR: [f32; 4] = [0.5, 0.5, 0.5, 0.95];
/// The label of the key the controller is on, the old console editions' yellow.
const FOCUS_COLOR: [f32; 4] = [1.0, 1.0, 0.33, 1.0];

/// A layer's rows of letters.
type Letters = [&'static str; ROWS];

/// The symbols, the same in every layout: the signs, then the accented letters of
/// German and French.
const SYMBOLS: Letters = [
    "@#$%&*()_+=",
    "-\\[]{}<>|~^",
    "\u{e4}\u{f6}\u{fc}\u{df}\u{e9}\u{e8}\u{e0}\u{e7}\u{f9}\u{ea}\u{e2}",
    "!?'\":;,./\u{20ac}`",
];

/// `layout`'s small letters and capitals.
const fn letters(layout: KeyboardLayout) -> [Letters; 2] {
    match layout {
        KeyboardLayout::Qwerty => [
            ["1234567890-", "qwertyuiop'", "asdfghjkl;!", "zxcvbnm,./?"],
            ["1234567890_", "QWERTYUIOP\"", "ASDFGHJKL:!", "ZXCVBNM,./?"],
        ],
        KeyboardLayout::Qwertz => [
            [
                "1234567890\u{df}",
                "qwertzuiop\u{fc}",
                "asdfghjkl\u{f6}\u{e4}",
                "yxcvbnm,.-/",
            ],
            [
                "1234567890?",
                "QWERTZUIOP\u{dc}",
                "ASDFGHJKL\u{d6}\u{c4}",
                "YXCVBNM;:_/",
            ],
        ],
        KeyboardLayout::Azerty => [
            [
                "1234567890-",
                "azertyuiop'",
                "qsdfghjklm\u{f9}",
                "wxcvbn,;:!/",
            ],
            ["1234567890_", "AZERTYUIOP\"", "QSDFGHJKLM%", "WXCVBN?.:!/"],
        ],
    }
}

/// `layout`'s name on its key and in the options.
#[must_use]
pub const fn layout_name(layout: KeyboardLayout) -> &'static str {
    match layout {
        KeyboardLayout::Qwerty => "QWERTY",
        KeyboardLayout::Qwertz => "QWERTZ",
        KeyboardLayout::Azerty => "AZERTY",
    }
}

/// Which keys show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layer {
    Lower,
    Upper,
    Symbols,
}

/// A key under the letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Shift,
    Symbols,
    Space,
    Left,
    Right,
    Backspace,
    Layout,
    Copy,
    Paste,
    Return,
    Done,
}

impl Op {
    /// The controller button that does the same from anywhere, for its glyph.
    const fn button(self) -> Option<&'static str> {
        match self {
            Self::Shift => Some("left_trigger"),
            Self::Symbols => Some("right_trigger"),
            Self::Space => Some("north"),
            Self::Left => Some("left_shoulder"),
            Self::Right => Some("right_shoulder"),
            Self::Backspace => Some("west"),
            Self::Layout => Some("back"),
            Self::Copy => Some("right_stick"),
            Self::Paste => Some("left_stick"),
            Self::Done => Some("start"),
            Self::Return => None,
        }
    }
}

/// The rows under the letters: each key and how many columns wide it is.
const OPS: [&[(Op, usize)]; 2] = [
    &[
        (Op::Shift, 2),
        (Op::Symbols, 2),
        (Op::Space, 3),
        (Op::Left, 1),
        (Op::Right, 1),
        (Op::Backspace, 2),
    ],
    &[
        (Op::Layout, 3),
        (Op::Copy, 2),
        (Op::Paste, 2),
        (Op::Return, 2),
        (Op::Done, 2),
    ],
];

/// What a key typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyPress {
    Char(char),
    Backspace,
    /// The field's cursor a character to the left, or to the right.
    Left,
    Right,
    /// All of the field's text to the clipboard, and the clipboard's into it.
    Copy,
    Paste,
    /// Enter: a new line, or what the field does with it.
    Return,
    /// The field is done with: the keyboard goes.
    Done,
    /// Another layout was chosen, to keep.
    Layout(KeyboardLayout),
    /// The keys changed (shift, symbols); nothing for the field.
    Layer,
}

/// The keyboard: which keys show and which one the controller is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PadKeyboard {
    layout: KeyboardLayout,
    layer: Layer,
    row: usize,
    column: usize,
    /// At the top of the screen, the field being in its lower half.
    top: bool,
    /// The lower edge of a field above the panel, which the panel leaves free.
    field_bottom: f32,
    /// The field completes what is typed (a command): the right stick's button does
    /// that there, not copying, and the d-pad is the field's arrows.
    completes: bool,
}

impl PadKeyboard {
    /// A keyboard of `layout` at the top of the screen (`top`) or at its bottom,
    /// wherever the field is not, the controller on the first letter.
    #[must_use]
    pub const fn new(top: bool, layout: KeyboardLayout) -> Self {
        Self {
            layout,
            layer: Layer::Lower,
            row: 1,
            column: 0,
            top,
            field_bottom: 0.0,
            completes: false,
        }
    }

    /// A keyboard for the field at `field` on a screen `height` tall, in the other
    /// half of it.
    #[must_use]
    pub fn beside(field: Rect, height: f32, layout: KeyboardLayout) -> Self {
        let top = field.y + field.h / 2.0 > height / 2.0;
        Self {
            field_bottom: if top { 0.0 } else { field.bottom() },
            ..Self::new(top, layout)
        }
    }

    /// For a field that completes what is typed (the chat, a command block's
    /// command), by the right stick's button.
    #[must_use]
    pub const fn completing(mut self) -> Self {
        self.completes = true;
        self
    }

    /// Whether the right stick's button completes, and the d-pad goes to the field.
    #[must_use]
    pub const fn completes(&self) -> bool {
        self.completes
    }

    /// The rows of letters that show.
    const fn letters(&self) -> Letters {
        let [lower, upper] = letters(self.layout);
        match self.layer {
            Layer::Lower => lower,
            Layer::Upper => upper,
            Layer::Symbols => SYMBOLS,
        }
    }

    /// The key under the letters the controller is on, with its first column and
    /// its width.
    fn op(&self) -> Option<(Op, usize, usize)> {
        let mut start = 0;
        for &(op, span) in *OPS.get(self.row.checked_sub(ROWS)?)? {
            if self.column < start + span {
                return Some((op, start, span));
            }
            start += span;
        }
        None
    }

    /// The d-pad: to the next key that way, around at the edges.
    pub fn arrow(&mut self, dir: Direction) {
        let rows = ROWS + OPS.len();
        // A wide key is left as one.
        let (start, span) = self
            .op()
            .map_or((self.column, 1), |(_, start, span)| (start, span));
        match dir {
            Direction::Up => self.row = (self.row + rows - 1) % rows,
            Direction::Down => self.row = (self.row + 1) % rows,
            Direction::Left => self.column = (start + COLUMNS - 1) % COLUMNS,
            Direction::Right => self.column = (start + span) % COLUMNS,
        }
    }

    /// Shift: between the small letters and the capitals.
    pub fn shift(&mut self) {
        self.layer = match self.layer {
            Layer::Lower => Layer::Upper,
            Layer::Upper | Layer::Symbols => Layer::Lower,
        };
    }

    /// Between the letters and the symbols.
    pub fn symbols(&mut self) {
        self.layer = match self.layer {
            Layer::Symbols => Layer::Lower,
            Layer::Lower | Layer::Upper => Layer::Symbols,
        };
    }

    /// On to the next layout, which it returns.
    pub fn next_layout(&mut self) -> KeyboardLayout {
        self.layout = self.layout.next();
        self.layout
    }

    /// The confirm button on the key the controller is on.
    pub fn press(&mut self) -> KeyPress {
        let Some((op, ..)) = self.op() else {
            return self
                .letters()
                .get(self.row)
                .and_then(|keys| keys.chars().nth(self.column))
                .map_or(KeyPress::Layer, KeyPress::Char);
        };
        match op {
            Op::Shift => {
                self.shift();
                KeyPress::Layer
            }
            Op::Symbols => {
                self.symbols();
                KeyPress::Layer
            }
            Op::Space => KeyPress::Char(' '),
            Op::Left => KeyPress::Left,
            Op::Right => KeyPress::Right,
            Op::Backspace => KeyPress::Backspace,
            Op::Layout => KeyPress::Layout(self.next_layout()),
            Op::Copy => KeyPress::Copy,
            Op::Paste => KeyPress::Paste,
            Op::Return => KeyPress::Return,
            Op::Done => KeyPress::Done,
        }
    }

    /// The panel on a screen of `(width, height)`.
    #[must_use]
    pub fn area(&self, (width, height): (f32, f32)) -> Rect {
        let pitch = KEY + GAP;
        let (columns, rows) = (COLUMNS, ROWS + OPS.len());
        let w = columns.nearest_as::<f32>() * pitch - GAP + 2.0 * RIM;
        let h = rows.nearest_as::<f32>() * pitch - GAP + 2.0 * RIM;
        let y = if self.top {
            TOP
        } else {
            let room = if self.completes { COMPLETION_ROOM } else { 0.0 };
            (height - h - BOTTOM)
                .max(self.field_bottom + room)
                .min(height - h - LEAST_BOTTOM)
                .max(TOP)
        };
        Rect::new(((width - w) / 2.0).round(), y, w, h)
    }

    /// Whether the panel leaves the button hints at the bottom of a screen of
    /// `size` free.
    #[must_use]
    pub fn leaves_hints(&self, size: (f32, f32)) -> bool {
        self.area(size).bottom() <= size.1 - BOTTOM
    }

    /// Draws the panel and its keys.
    pub fn draw(&self, ui: &mut Ui) {
        let pitch = KEY + GAP;
        let area = self.area((ui.width, ui.height));
        ui.fill(area, PANEL_COLOR);
        let (left, mut key_y) = (area.x + RIM, area.y + RIM);
        for (row, keys) in self.letters().iter().enumerate() {
            let mut key_x = left;
            for (column, key) in keys.chars().enumerate() {
                let focused = (row, column) == (self.row, self.column);
                let mut utf8 = [0; 4];
                let rect = Rect::new(key_x, key_y, KEY, KEY);
                draw_key(ui, rect, key.encode_utf8(&mut utf8), None, focused);
                key_x += pitch;
            }
            key_y += pitch;
        }
        let on = self.op().map(|(op, ..)| op);
        for ops in OPS {
            let mut key_x = left;
            for &(op, span) in ops {
                let label = match op {
                    Op::Shift => "Aa",
                    Op::Symbols => "#+=",
                    Op::Space => ui.tr("melon.controller.hint.space"),
                    Op::Left => "<",
                    Op::Right => ">",
                    Op::Backspace => "<-",
                    Op::Layout => layout_name(self.layout),
                    Op::Copy => ui.tr("melon.controller.keyboard.copy"),
                    Op::Paste => ui.tr("melon.controller.keyboard.paste"),
                    Op::Return => ui.tr("melon.controller.keyboard.enter"),
                    Op::Done => ui.tr("melon.controller.hint.done"),
                };
                let width = span.nearest_as::<f32>() * pitch - GAP;
                let rect = Rect::new(key_x, key_y, width, KEY);
                let button = op.button().filter(|_| !(self.completes && op == Op::Copy));
                draw_key(ui, rect, label, button, on == Some(op));
                key_x += width + GAP;
            }
            key_y += pitch;
        }
    }
}

/// One key at `rect`: its label in the middle, or lower with the glyph of the
/// `button` that does the same in its top left corner.
fn draw_key(ui: &mut Ui, rect: Rect, label: &str, button: Option<&'static str>, focused: bool) {
    let (key, text) = if focused {
        (FOCUS_KEY_COLOR, FOCUS_COLOR)
    } else {
        (KEY_COLOR, [1.0; 4])
    };
    ui.fill(rect, key);
    let assets = ui.assets;
    let glyph = button.and_then(|button| {
        let set = assets.pad_glyphs.active.as_deref()?;
        assets.pad_glyphs.hint(set, button)
    });
    let x = rect.x + (rect.w - ui.text_width(label)) / 2.0;
    let y = match glyph {
        Some(glyph) => {
            let width = glyph.width * GLYPH / glyph.height.max(1.0);
            glyph
                .sprite
                .draw(ui.draw_list, rect.x + 1.0, rect.y + 1.0, width, GLYPH);
            rect.bottom() - 10.0
        }
        None => rect.y + (rect.h - 8.0) / 2.0,
    };
    ui.text(label, x.round(), y.round(), text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layer_and_row_of_keys_fills_the_columns() {
        for &layout in KeyboardLayout::ALL {
            for layer in letters(layout).into_iter().chain([SYMBOLS]) {
                for row in layer {
                    assert_eq!(row.chars().count(), COLUMNS, "{row}");
                }
            }
        }
        for ops in OPS {
            assert_eq!(ops.iter().map(|&(_, span)| span).sum::<usize>(), COLUMNS);
        }
    }

    #[test]
    fn the_keys_type_and_the_rows_under_them_change_them() {
        let mut keys = PadKeyboard::new(false, KeyboardLayout::Qwerty);
        assert_eq!(keys.press(), KeyPress::Char('q'));
        keys.arrow(Direction::Left);
        assert_eq!(keys.press(), KeyPress::Char('\''), "around the edge");
        keys.arrow(Direction::Up);
        assert_eq!(keys.press(), KeyPress::Char('-'));
        // Up from the digits is the last row, whose keys are wide.
        keys.arrow(Direction::Up);
        assert_eq!(keys.press(), KeyPress::Done);
        keys.arrow(Direction::Left);
        assert_eq!(keys.press(), KeyPress::Return, "a wide key is one step");
        keys.arrow(Direction::Right);
        keys.arrow(Direction::Right);
        assert_eq!(keys.press(), KeyPress::Layout(KeyboardLayout::Qwertz));
        keys.arrow(Direction::Up);
        assert_eq!(keys.press(), KeyPress::Layer, "shift");
        keys.arrow(Direction::Down);
        keys.arrow(Direction::Down);
        keys.arrow(Direction::Down);
        assert_eq!(keys.press(), KeyPress::Char('Q'));
        keys.symbols();
        assert_eq!(keys.press(), KeyPress::Char('-'));
        keys.symbols();
        keys.arrow(Direction::Down);
        keys.arrow(Direction::Down);
        assert_eq!(
            keys.press(),
            KeyPress::Char('y'),
            "the layout is QWERTZ now"
        );
    }

    #[test]
    fn the_panel_leaves_the_field_and_a_line_of_completions_free() {
        // A command block's line, on the smallest usual GUI and on bigger ones.
        let field = Rect::new(63.0, 50.0, 300.0, 20.0);
        let keys = |height| PadKeyboard::beside(field, height, KeyboardLayout::Qwerty).completing();
        for height in [240.0, 270.0, 360.0] {
            let area = keys(height).area((427.0, height));
            assert!(area.y >= field.bottom() + 13.0, "{height}: {area:?}");
            assert!(area.bottom() <= height, "{height}: {area:?}");
        }
        assert!(!keys(240.0).leaves_hints((427.0, 240.0)));
        assert!(keys(270.0).leaves_hints((480.0, 270.0)));
        // A field in the lower half has it at the top.
        let chat = Rect::new(4.0, 228.0, 423.0, 12.0);
        let area = PadKeyboard::beside(chat, 240.0, KeyboardLayout::Qwerty).area((427.0, 240.0));
        assert!(area.y == TOP && area.bottom() < chat.y);
    }

    #[test]
    fn the_layouts_go_around() {
        let mut keys = PadKeyboard::new(true, KeyboardLayout::Azerty);
        assert_eq!(keys.next_layout(), KeyboardLayout::Qwerty);
        assert_eq!(keys.next_layout(), KeyboardLayout::Qwertz);
    }
}
