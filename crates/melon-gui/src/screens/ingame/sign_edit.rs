//! Vanilla `AbstractSignEditScreen`: `SignEditScreen` and `HangingSignEditScreen`.

use crate::background::push_transparent_background;
use crate::input_state;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::font::{Font, strip_codes};
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::text_input::{Edit, TextInput};
use crate::widgets::{Rect, Ui};
use melon_base::gfx::TextureId;
use melon_core::math::argb;
use melon_world::sign::{LINES, SignBlock};
use miraculix::cast::Cast;

/// The longest line `ServerboundSignUpdatePacket` takes.
const MAX_LINE_LENGTH: usize = 384;
/// The Done button's place in the focus order, after the lines.
const DONE: usize = LINES;

/// What the player writes on.
pub struct SignToEdit {
    pub block: SignBlock,
    /// What it says so far.
    pub lines: [String; LINES],
    /// `0xAARRGGBB`.
    pub text_color: u32,
    /// `textures/gui/signs` or `hanging_signs`, of its wood.
    pub board: Option<TextureId>,
}

pub struct SignEditScreen {
    block: SignBlock,
    board: Option<TextureId>,
    text_color: u32,
    inputs: [TextInput; LINES],
    /// Where the lines are, laid out by `resize`.
    rects: [Rect; LINES],
    done: Button,
    /// The line with the cursor, or [`DONE`].
    focus: usize,
    /// The left button went down on the focused line and is still held.
    selecting: bool,
    mouse: (f32, f32),
    /// The text's left edge in the focused line, as last drawn.
    text_x: std::cell::Cell<f32>,
}

impl SignEditScreen {
    #[must_use]
    pub fn new(sign: &SignToEdit) -> Self {
        Self {
            block: sign.block,
            board: sign.board,
            text_color: sign.text_color,
            inputs: sign.lines.each_ref().map(|line| {
                let mut input = TextInput::new(MAX_LINE_LENGTH).without_shadow();
                input.set_value(line);
                input
            }),
            rects: [Rect::new(0.0, 0.0, 0.0, 0.0); LINES],
            done: Button::sized("gui.done", BUTTON_W, BUTTON_H),
            focus: 0,
            selecting: false,
            mouse: (0.0, 0.0),
            text_x: std::cell::Cell::new(0.0),
        }
    }

    /// `SignLineEditBox.setFocused`: the line left is shown from its end.
    fn set_focus(&mut self, focus: usize) {
        if focus == self.focus {
            return;
        }
        if let Some(left) = self.inputs.get_mut(self.focus) {
            left.set_cursor(left.len());
        }
        self.focus = focus;
        self.done.focused = focus == DONE;
        if let Some(input) = self.inputs.get_mut(focus) {
            input.restart_blink();
        }
    }

    fn lines(&self) -> [String; LINES] {
        self.inputs.each_ref().map(TextInput::value)
    }

    /// A key for the focused line. Whether its text changed.
    fn edit(&mut self, event: TextEvent, font: &Font) -> bool {
        let max_width = self.block.max_line_width();
        let Some(input) = self.inputs.get_mut(self.focus) else {
            return false;
        };
        let event = match event {
            TextEvent::Paste(text) => TextEvent::Paste(strip_codes(&text).into_owned()),
            event => event,
        };
        let before = input.clone();
        if input.handle(&event) != Edit::Changed {
            return false;
        }
        // `EditBox.canChangeValueTo`: too wide is refused, unless it got no wider.
        let width = line_width(font, input);
        if width > max_width && width > line_width(font, &before) {
            *input = before;
            return false;
        }
        true
    }

    fn line_at(&self, x: f32, y: f32) -> Option<usize> {
        self.rects.iter().position(|rect| rect.contains(x, y))
    }

    /// `extractSignBackground`.
    fn draw_board(&self, ui: &mut Ui) {
        let Some(board) = self.board else {
            return;
        };
        let (x, y) = (ui.width / 2.0, ui.height / 2.0);
        // A wall sign's post isn't shown.
        let (rect, shown) = match (self.block.hanging, self.block.wall) {
            (true, _) => ([-8.0, -16.0, 16.0, 16.0].map(|v| v * 4.5), 1.0),
            (false, true) => ([-12.0, -13.0, 24.0, 12.0].map(|v| v * 3.9), 12.0 / 26.0),
            (false, false) => ([-12.0, -13.0, 24.0, 26.0].map(|v| v * 3.9), 1.0),
        };
        ui.draw_list.push_rect(
            board,
            [x + rect[0], y + rect[1], rect[2], rect[3]],
            [0.0, 0.0, 1.0, shown],
            [1.0; 4],
        );
    }
}

/// `Font.width`.
fn line_width(font: &Font, input: &TextInput) -> f32 {
    font.text_width(&input.value()).ceil()
}

impl Screen for SignEditScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let spacing = self.block.line_height();
        let offset = if self.block.hanging { -22.0 } else { -26.0 };
        let lines = LINES.nearest_as::<f32>();
        let top = (height / 2.0).floor() - (spacing * lines / 2.0).floor() + offset;
        for (i, (rect, input)) in self.rects.iter_mut().zip(&self.inputs).enumerate() {
            let w = line_width(&ctx.assets.font, input)
                .max(self.block.max_line_width())
                .min(width);
            *rect = Rect::new(
                ((width - w) / 2.0).floor(),
                top + i.nearest_as::<f32>() * spacing,
                w,
                spacing,
            );
        }
        self.done.x = ((width - BUTTON_W) / 2.0).floor();
        self.done.y = HeaderFooter::DEFAULT.footer_button_y(height);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.done.update_hover(x, y);
        self.selecting &= input_state::left_held();
        let text_x = self.text_x.get();
        if self.selecting
            && let Some(input) = self.inputs.get_mut(self.focus)
        {
            input.drag(x.floor() - text_x);
        }
    }

    fn cursor(&self) -> CursorKind {
        if self.done.hovered {
            CursorKind::Pointer
        } else if self.line_at(self.mouse.0, self.mouse.1).is_some() {
            CursorKind::Text
        } else {
            CursorKind::Default
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.done.clicked(x, y) {
            ctx.click();
            return ScreenAction::Back;
        }
        if let Some(line) = self.line_at(x, y) {
            self.set_focus(line);
            let input = &mut self.inputs[line];
            let (rect, font) = (self.rects[line], &ctx.assets.font);
            let text_x = text_left(font, input, rect);
            self.text_x.set(text_x);
            input.click(x.floor() - text_x, ctx.modifiers.shift);
            self.selecting = true;
        }
        ScreenAction::None
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.selecting = false;
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        let stops = DONE + 1;
        match event {
            TextEvent::Enter | TextEvent::Char(' ') if self.focus == DONE => {
                ctx.click();
                return ScreenAction::Back;
            }
            TextEvent::Enter => self.set_focus((self.focus + 1) % LINES),
            TextEvent::Tab { shift: false } => self.set_focus((self.focus + 1) % stops),
            TextEvent::Tab { shift: true } => self.set_focus((self.focus + stops - 1) % stops),
            TextEvent::Down => self.set_focus((self.focus + 1).min(DONE)),
            TextEvent::Up => self.set_focus(self.focus.saturating_sub(1)),
            event => {
                if self.edit(event, &ctx.assets.font) {
                    return ScreenAction::WriteSign(self.lines());
                }
            }
        }
        ScreenAction::None
    }

    fn is_pause_screen(&self) -> bool {
        false
    }

    /// `isInGameUi`: the plain veil.
    fn blurs_background(&self) -> bool {
        false
    }

    fn edits_sign(&self) -> bool {
        true
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        push_transparent_background(ui.draw_list, ui.assets.white, ui.width, ui.height);
        self.draw_board(ui);
        let title = ui.tr(if self.block.hanging {
            "hanging_sign.edit"
        } else {
            "sign.edit"
        });
        ui.title(title, HeaderFooter::DEFAULT.title_y());
        let color = argb(self.text_color);
        for (i, (rect, input)) in self.rects.iter().zip(&self.inputs).enumerate() {
            let focused = i == self.focus;
            ui.text_target(*rect);
            let text_x = text_left(&ui.assets.font, input, *rect);
            if focused {
                self.text_x.set(text_x);
            }
            input.draw(
                ui.draw_list,
                ui.assets.glyphs(),
                (text_x, rect.y),
                rect.w,
                color,
                focused,
            );
        }
        self.done.draw(ui);
    }
}

/// `EditBox.updateTextPosition` of a centred box: where the text shown starts.
fn text_left(font: &Font, input: &TextInput, rect: Rect) -> f32 {
    let (start, end) = input.window(font, rect.w);
    let width = font.text_width(&input.slice(start, end)).ceil();
    rect.x + ((rect.w - width) / 2.0).trunc()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::font::{Glyph, GlyphKind};

    fn screen(lines: [&str; LINES]) -> SignEditScreen {
        SignEditScreen::new(&SignToEdit {
            block: SignBlock::of(pumpkin_data::Block::OAK_SIGN.default_state.id.as_u16()).unwrap(),
            lines: lines.map(str::to_owned),
            text_color: 0xFF00_0000,
            board: None,
        })
    }

    /// A character takes 6 pixels here, so a sign's 90 hold 15.
    #[test]
    fn a_line_takes_what_fits_the_board() {
        let glyphs = ('a'..='z').map(|c| (c, Glyph::new(GlyphKind::Space, 6.0)));
        let font = Font::from_bitmaps(glyphs.collect(), Vec::new());
        let mut screen = screen(["", "", "", ""]);
        assert!(screen.edit(TextEvent::Paste("\u{a7}aabc".into()), &font));
        assert_eq!(screen.lines()[0], "abc");
        assert!(!screen.edit(TextEvent::Paste("m".repeat(13)), &font));
        assert_eq!(screen.lines()[0], "abc", "too wide: refused whole");
        assert!(screen.edit(TextEvent::Paste("m".repeat(12)), &font));
        screen.set_focus(2);
        assert!(screen.edit(TextEvent::Char('x'), &font));
        assert_eq!(screen.lines(), ["abcmmmmmmmmmmmm", "", "x", ""]);
    }
}
