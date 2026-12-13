//! `RealmsGenericErrorScreen`: a title, the details in soft red, and OK.

use melon_services::realms::RealmsServiceError;
use miraculix::cast::Cast;

use super::screen::{COLOR_SOFT_RED, rgb3};
use super::text::{RealmsText, key_with};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, StyledText};
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use melon_protocol::component::Component;

/// `RealmsGenericErrorScreen.GENERIC_TITLE`.
const GENERIC_TITLE: &str = "mco.errorMessage.generic";

/// What OK (and Escape) does: `setScreen(nextScreen)`.
pub type NextScreen = Box<dyn FnMut(&ScreenContext) -> ScreenAction>;

/// `RealmsGenericErrorScreen`.
pub struct RealmsGenericErrorScreen {
    title: RealmsText,
    detail: RealmsText,
    next: NextScreen,
    title_line: StyledText,
    detail_lines: Vec<StyledText>,
    ok: WidgetSet<()>,
    width: f32,
}

impl RealmsGenericErrorScreen {
    /// `new RealmsGenericErrorScreen(title, message, nextScreen)`; OK goes back to the screen
    /// below unless [`Self::then`] says otherwise.
    #[must_use]
    pub fn new(title: impl Into<RealmsText>, detail: impl Into<RealmsText>) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            next: Box::new(|_| ScreenAction::Back),
            title_line: StyledText::default(),
            detail_lines: Vec::new(),
            ok: WidgetSet::new().with_button((), Button::sized("gui.ok", WIDE_BUTTON_W, BUTTON_H)),
            width: 0.0,
        }
    }

    /// `new RealmsGenericErrorScreen(message, nextScreen)`: `mco.errorMessage.generic`.
    #[must_use]
    pub fn generic(detail: impl Into<RealmsText>) -> Self {
        Self::new(GENERIC_TITLE, detail)
    }

    /// `new RealmsGenericErrorScreen(realmsServiceException, nextScreen)`:
    /// `ErrorMessage.forServiceError`.
    #[must_use]
    pub fn service(error: &RealmsServiceError) -> Self {
        let (title, detail) = service_error_texts(error);
        Self::new(title, detail)
    }

    /// `nextScreen`: what OK and Escape do instead of going back.
    #[must_use]
    pub fn then(mut self, next: impl FnMut(&ScreenContext) -> ScreenAction + 'static) -> Self {
        self.next = Box::new(next);
        self
    }

    /// `onClose`.
    fn close(&mut self, ctx: &ScreenContext) -> ScreenAction {
        (self.next)(ctx)
    }
}

/// `ErrorMessage.forServiceError`: `mco.errorMessage.realmsService.realmsError` with the code,
/// and the error's message.
#[must_use]
pub fn service_error_texts(error: &RealmsServiceError) -> (RealmsText, RealmsText) {
    let code = Component::text(error.error_code().to_string());
    (
        key_with("mco.errorMessage.realmsService.realmsError", vec![code]).into(),
        error.error_message().into(),
    )
}

impl Screen for RealmsGenericErrorScreen {
    /// `init`: OK 200 wide at `height - 52`, the details wrapped to three quarters of the width.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        self.title_line = self.title.styled(ctx.lang);
        // `ComponentUtils.mergeStyles(detail, color -2142128)`: runs with no colour of their
        // own are soft red.
        let detail = self
            .detail
            .styled(ctx.lang)
            .with_default_color(rgb3(COLOR_SOFT_RED));
        self.detail_lines = text::wrap(&ctx.assets.font, &detail, (width * 3.0 / 4.0).floor());
        let center = (width / 2.0).floor();
        self.ok.set_position((), center - 100.0, height - 52.0);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.ok.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.ok.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.ok.click(x, y) {
            Some(()) => {
                ctx.click();
                self.close(ctx)
            }
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.ok.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                self.close(ctx)
            }
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.close(ctx))
    }

    /// The title at y 80, the details from y 100, 9 apart.
    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let width = ui.styled_width(&self.title_line);
        ui.styled(
            &self.title_line,
            center - (width / 2.0).floor(),
            80.0,
            [1.0; 3],
        );
        for (i, line) in self.detail_lines.iter().enumerate() {
            let width = ui.styled_width(line);
            let y = 100.0 + i.nearest_as::<f32>() * 9.0;
            ui.styled(
                line,
                center - (width / 2.0).floor(),
                y,
                rgb3(COLOR_SOFT_RED),
            );
        }
        self.ok.draw(ui);
    }
}
