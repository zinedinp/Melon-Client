//! `RealmsConfirmScreen`: two centred lines, Yes and No.

use super::screen::row;
use super::text::RealmsText;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::StyledText;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};

/// The buttons' width.
const BUTTON_W: f32 = 100.0;

/// `callback.accept(yes)`: what the screen does with the answer.
pub type ConfirmCallback = Box<dyn FnMut(bool, &ScreenContext) -> ScreenAction>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Yes,
    No,
}

/// `RealmsConfirmScreen`.
pub struct RealmsConfirmScreen {
    callback: ConfirmCallback,
    title1: RealmsText,
    title2: RealmsText,
    lines: [StyledText; 2],
    widgets: WidgetSet<Id>,
    width: f32,
}

impl RealmsConfirmScreen {
    /// `new RealmsConfirmScreen(callback, title1, title2)`.
    #[must_use]
    pub fn new(
        title1: impl Into<RealmsText>,
        title2: impl Into<RealmsText>,
        callback: impl FnMut(bool, &ScreenContext) -> ScreenAction + 'static,
    ) -> Self {
        Self {
            callback: Box::new(callback),
            title1: title1.into(),
            title2: title2.into(),
            lines: [StyledText::default(), StyledText::default()],
            widgets: WidgetSet::new()
                .with_button(Id::Yes, Button::sized("gui.yes", BUTTON_W, BUTTON_H))
                .with_button(Id::No, Button::sized("gui.no", BUTTON_W, BUTTON_H)),
            width: 0.0,
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        (self.callback)(id == Id::Yes, ctx)
    }
}

impl Screen for RealmsConfirmScreen {
    /// `RealmsConfirmScreen.init`: Yes at `width / 2 - 105`, No at `width / 2 + 5`, on `row(9)`.
    fn resize(&mut self, ctx: &ScreenContext) {
        self.width = ctx.width();
        self.lines = [self.title1.styled(ctx.lang), self.title2.styled(ctx.lang)];
        let center = (self.width / 2.0).floor();
        self.widgets.set_position(Id::Yes, center - 105.0, row(9));
        self.widgets.set_position(Id::No, center + 5.0, row(9));
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    /// `extractRenderState`: the lines on `row(3)` and `row(5)`.
    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        for (line, y) in self.lines.iter().zip([row(3), row(5)]) {
            let width = ui.styled_width(line);
            ui.styled(line, center - (width / 2.0).floor(), y, [1.0; 3]);
        }
        self.widgets.draw(ui);
    }
}
