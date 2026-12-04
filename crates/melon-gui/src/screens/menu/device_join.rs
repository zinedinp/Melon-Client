//! A controller no player owns pressed a button: whose it is, with its
//! picture. The d-pad moves the focus and the bottom face button presses,
//! so the controller itself can answer.

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, SPACING, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

const GREY: [f32; 4] = [0.63, 0.63, 0.63, 1.0];
/// The controller's picture at twice its pixels, above the title.
const PICTURE_SCALE: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Use,
    UseAlways,
    AddPlayer,
    Ignore,
}

const CHOICES: [Choice; 4] = [
    Choice::Use,
    Choice::UseAlways,
    Choice::AddPlayer,
    Choice::Ignore,
];

pub struct DeviceJoinScreen {
    /// The device's id in the input hub.
    device: u64,
    name: String,
    /// Its glyph set, for its picture.
    set: String,
    widgets: WidgetSet<Choice>,
    width: f32,
    /// Where the title and the note under the buttons go.
    title_y: f32,
    note_y: f32,
}

impl DeviceJoinScreen {
    #[must_use]
    pub fn new(device: u64, name: String, set: String) -> Self {
        let mut widgets = WidgetSet::new()
            .with_button(
                Choice::Use,
                Button::sized("melon.controller.join.use", WIDE_BUTTON_W, BUTTON_H),
            )
            .with_button(
                Choice::UseAlways,
                Button::sized("melon.controller.join.useAlways", WIDE_BUTTON_W, BUTTON_H),
            )
            .with_button(
                Choice::AddPlayer,
                Button::sized("melon.controller.join.addPlayer", WIDE_BUTTON_W, BUTTON_H),
            )
            .with_button(
                Choice::Ignore,
                Button::sized("melon.controller.join.ignore", WIDE_BUTTON_W, BUTTON_H),
            );
        // More players come with split screen.
        widgets.set_enabled(Choice::AddPlayer, false);
        widgets.focus(Choice::Use);
        Self {
            device,
            name,
            set,
            widgets,
            width: 0.0,
            title_y: 0.0,
            note_y: 0.0,
        }
    }

    fn choose(&self, choice: Choice, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match choice {
            Choice::Use => ScreenAction::ClaimDevice {
                device: self.device,
                remember: false,
            },
            Choice::UseAlways => ScreenAction::ClaimDevice {
                device: self.device,
                remember: true,
            },
            Choice::AddPlayer => ScreenAction::None,
            Choice::Ignore => ScreenAction::Back,
        }
    }
}

impl Screen for DeviceJoinScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let step = BUTTON_H + 4.0;
        let buttons_h = step * 4.0;
        let top = ((height - buttons_h) / 2.0).floor();
        self.title_y = top - 2.0 * LINE_HEIGHT - SPACING;
        self.widgets
            .column(&CHOICES, ((width - WIDE_BUTTON_W) / 2.0).floor(), top, step);
        self.note_y = top + buttons_h + SPACING;
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(choice) => self.choose(choice, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(choice) => self.choose(choice, ctx),
            _ => ScreenAction::None,
        }
    }

    fn asks_about_device(&self) -> Option<u64> {
        Some(self.device)
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let center = self.width / 2.0;
        if let Some(picture) = ctx.assets.pad_glyphs.preview(&self.set) {
            let (w, h) = (
                picture.width * PICTURE_SCALE,
                picture.height * PICTURE_SCALE,
            );
            let top = (self.title_y - h - SPACING).max(SPACING);
            ui.sprite(
                picture.sprite,
                Rect::new((center - w / 2.0).floor(), top, w, h),
            );
        }
        let title = ctx
            .lang
            .format("melon.controller.join.title", &[&self.name]);
        ui.centered(&title, center, self.title_y, [1.0; 4]);
        let question = ctx.lang.get("melon.controller.join.question");
        ui.centered(question, center, self.title_y + LINE_HEIGHT, GREY);
        self.widgets.draw(ui);
        let note = ctx.lang.get("melon.controller.join.addPlayerLater");
        ui.centered(note, center, self.note_y, GREY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_choice_has_the_focus_and_more_players_wait() {
        let screen = DeviceJoinScreen::new(7, "DualSense".into(), "ps5".into());
        assert_eq!(screen.widgets.focused(), Some(Choice::Use));
        assert!(!screen.widgets.button(Choice::AddPlayer).enabled);
        assert_eq!(screen.asks_about_device(), Some(7));
    }
}
