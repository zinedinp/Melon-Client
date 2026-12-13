//! `PlayerOptionsScreen.confirmRemoveFriend`'s `PopupScreen`: Remove Friend over
//! the Player Options, with Remove and Cancel.

use std::cell::Cell;
use std::rc::Rc;

use miraculix::cast::Cast;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::friends::styled_key;
use crate::text::{self, Format, StyledText};
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `PopupScreen.SPACING`, `BUTTON_SPACING`, `BG_BORDER_WITH_SPACING`.
const SPACING: f32 = 12.0;
const BUTTON_SPACING: f32 = 6.0;
const BORDER: f32 = 18.0;
/// `POPUP_DEFAULT_WIDTH` less the borders: the content's width.
const CONTENT_W: f32 = 250.0 - 2.0 * BORDER;
/// `Button.DEFAULT_WIDTH`: the buttons' widest.
const MAX_BUTTON_W: f32 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PopupButton {
    Remove,
    Cancel,
}

/// `new PopupScreen.Builder(this, UNFRIEND).addMessage(CONFIRM_UNFRIEND)`, its
/// Remove and Cancel.
pub(crate) struct RemovePopup {
    /// Set when Remove is pressed, for the screen below to act on.
    confirmed: Rc<Cell<bool>>,
    widgets: WidgetSet<PopupButton>,
    title: Vec<StyledText>,
    message: Vec<StyledText>,
    layout: Rect,
}

impl RemovePopup {
    pub(crate) fn new(confirmed: Rc<Cell<bool>>) -> Self {
        // `buildButtonRow`: the row shares the width, at most 150 a button.
        let button_w = ((CONTENT_W - BUTTON_SPACING) / 2.0)
            .trunc()
            .min(MAX_BUTTON_W);
        Self {
            confirmed,
            widgets: WidgetSet::new()
                .with_button(
                    PopupButton::Remove,
                    Button::sized("gui.remove", button_w, BUTTON_H),
                )
                .with_button(
                    PopupButton::Cancel,
                    Button::sized("gui.cancel", button_w, BUTTON_H),
                ),
            title: Vec::new(),
            message: Vec::new(),
            layout: Rect::default(),
        }
    }

    fn press(&self, button: PopupButton) -> ScreenAction {
        if button == PopupButton::Remove {
            self.confirmed.set(true);
        }
        ScreenAction::Back
    }
}

/// Centred lines from `top`.
fn draw_centered_lines(ui: &mut Ui, lines: &[StyledText], center: f32, top: f32) {
    for (i, line) in lines.iter().enumerate() {
        let width = ui.styled_width(line);
        let y = top + i.nearest_as::<f32>() * 9.0;
        ui.styled(line, center - (width / 2.0).trunc(), y, [1.0; 3]);
    }
}

impl Screen for RemovePopup {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let font = &ctx.assets.font;
        let title = styled_key(
            ctx.lang,
            "gui.player_options.unfriend",
            None,
            &[Format::Bold],
        );
        self.title = text::wrap(font, &title, CONTENT_W);
        let message = StyledText::plain(ctx.lang.get("gui.player_options.unfriend.confirm"));
        self.message = text::wrap(font, &message, CONTENT_W);
        let lines_h = |lines: &[StyledText]| lines.len().nearest_as::<f32>() * 9.0;
        let h = lines_h(&self.title) + SPACING + lines_h(&self.message) + SPACING + BUTTON_H;
        let x = ((width - CONTENT_W) / 2.0).trunc();
        let y = ((height - h) / 2.0).trunc();
        self.layout = Rect::new(x, y, CONTENT_W, h);
        self.widgets.row(
            &[PopupButton::Remove, PopupButton::Cancel],
            x,
            y + h - BUTTON_H,
            BUTTON_SPACING,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(button) => {
                ctx.click();
                self.press(button)
            }
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(button) => {
                ctx.click();
                self.press(button)
            }
            _ => ScreenAction::None,
        }
    }

    /// `PopupScreen.extractBackground` over its background screen: no blur.
    fn blurs_background(&self) -> bool {
        false
    }

    fn draws_screen_below(&self) -> bool {
        true
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        crate::background::push_transparent_background(
            ui.draw_list,
            ui.assets.white,
            ui.width,
            ui.height,
        );
        let layout = self.layout;
        ui.sprite(
            ui.assets.friends.popup,
            Rect::new(
                layout.x - BORDER,
                layout.y - BORDER,
                layout.w + 2.0 * BORDER,
                layout.h + 2.0 * BORDER,
            ),
        );
        let center = layout.x + (layout.w / 2.0).trunc();
        draw_centered_lines(ui, &self.title, center, layout.y);
        let message_y = layout.y + self.title.len().nearest_as::<f32>() * 9.0 + SPACING;
        draw_centered_lines(ui, &self.message, center, message_y);
        self.widgets.draw(ui);
    }
}
