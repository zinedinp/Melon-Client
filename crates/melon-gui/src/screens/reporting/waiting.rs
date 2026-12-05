//! Vanilla `GenericWaitingScreen` as the report screens use it: sending, sent, failed.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

use melon_protocol::component::{Component, Style, TextColor};
use melon_services::ReportSendError;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::StyledText;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use miraculix::cast::Cast;

use super::context::context;
use super::ui::{DIM_GRAY, draw_centered};

/// `TITLE_Y`, `MESSAGE_Y`, `MESSAGE_MAX_WIDTH`.
const TITLE_Y: f32 = 80.0;
const MESSAGE_Y: f32 = 120.0;
const MESSAGE_MAX_WIDTH: f32 = 360.0;
/// `createCompleted`'s `disableButtonTicks`.
const DISABLE_TICKS: u32 = 20;
/// `LoadingDotsText`'s frames, a step every 300 ms.
const DOTS: [&str; 4] = ["O o o", "o O o", "o o O", "o O o"];
const DOTS_STEP_MS: u128 = 300;

/// What the button does.
enum Then {
    /// Sending: Cancel goes back to the report, which the answer no longer reaches.
    Cancel(Receiver<Result<(), ReportSendError>>),
    /// Sent: Done closes every screen.
    CloseAll,
    /// Failed: Back to the report.
    Back,
}

/// `AbstractReportScreen.sendReport`'s waiting screen and its outcomes.
pub struct WaitingScreen {
    title: Component,
    message: Option<Component>,
    dots: bool,
    then: Then,
    /// The report screen below: set once the report went out, so it keeps no draft.
    closed: Rc<Cell<bool>>,
    widgets: WidgetSet<()>,
    disable_ticks: u32,
    /// The title and the message's lines in the current language.
    title_text: StyledText,
    lines: Vec<StyledText>,
    width: f32,
}

impl WaitingScreen {
    /// `createWaiting(REPORT_SENDING_TITLE, GUI_CANCEL, ...)`.
    #[must_use]
    pub fn sending(answer: Receiver<Result<(), ReportSendError>>, closed: Rc<Cell<bool>>) -> Self {
        Self::new(
            bold_key("gui.abuseReport.sending.title"),
            None,
            Then::Cancel(answer),
            "gui.cancel",
            closed,
        )
    }

    /// `onReportSendSuccess`: `createCompleted(REPORT_SENT_TITLE, REPORT_SENT_MESSAGE, GUI_DONE, ...)`.
    fn sent(closed: Rc<Cell<bool>>) -> Self {
        Self::new(
            bold_key("gui.abuseReport.sent.title"),
            Some(Component::translatable(
                "gui.abuseReport.report_sent_msg",
                Vec::new(),
            )),
            Then::CloseAll,
            "gui.done",
            closed,
        )
    }

    /// `displayReportSendError`: the message in red, Back to the report.
    #[must_use]
    pub fn failed(message: Component, closed: Rc<Cell<bool>>) -> Self {
        Self::new(
            bold_key("gui.abuseReport.error.title"),
            Some(message.with_style(Style::colored(TextColor::RED))),
            Then::Back,
            "gui.back",
            closed,
        )
    }

    fn new(
        title: Component,
        message: Option<Component>,
        then: Then,
        button: &'static str,
        closed: Rc<Cell<bool>>,
    ) -> Self {
        let dots = matches!(then, Then::Cancel(_));
        let mut widgets =
            WidgetSet::new().with_button((), Button::sized(button, BUTTON_W, BUTTON_H));
        let disable_ticks = if dots { 0 } else { DISABLE_TICKS };
        widgets.set_enabled((), disable_ticks == 0);
        Self {
            title,
            message,
            dots,
            then,
            closed,
            widgets,
            disable_ticks,
            title_text: StyledText::default(),
            lines: Vec::new(),
            width: 0.0,
        }
    }

    /// `onClose`: the button's callback.
    fn close(&mut self) -> ScreenAction {
        match self.then {
            Then::Cancel(_) | Then::Back => ScreenAction::Back,
            Then::CloseAll => ScreenAction::CloseAll,
        }
    }

    fn press(&mut self, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        self.close()
    }
}

/// `Component.translatable(key).withStyle(BOLD)`.
fn bold_key(key: &'static str) -> Component {
    let style = Style {
        bold: Some(true),
        ..Style::default()
    };
    Component::translatable(key, Vec::new()).with_style(style)
}

/// The error screen's message for a failed send (`onReportSendError`).
#[must_use]
pub fn send_error_message(error: &ReportSendError) -> Component {
    let args = error.argument().into_iter().map(Component::text).collect();
    Component::translatable(error.translation_key(), args)
}

impl Screen for WaitingScreen {
    /// `init`: the button below the message, at most 40 above the bottom.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        self.title_text = StyledText::from_component(&self.title, ctx.lang);
        self.lines = self.message.as_ref().map_or_else(Vec::new, |message| {
            crate::text::wrap(
                &ctx.assets.font,
                &StyledText::from_component(message, ctx.lang),
                MESSAGE_MAX_WIDTH,
            )
        });
        let spacing = (self.lines.len() + 1).max(5).nearest_as::<f32>() * LINE_HEIGHT;
        let y = (MESSAGE_Y + spacing).min(height - 40.0);
        self.widgets
            .set_position((), ((width - BUTTON_W) / 2.0).floor(), y);
    }

    fn tick(&mut self) {
        self.disable_ticks = self.disable_ticks.saturating_sub(1);
        self.widgets.set_enabled((), self.disable_ticks == 0);
    }

    /// The answer, once it comes (`sendFuture.handleAsync`).
    fn poll(&mut self) -> ScreenAction {
        let Then::Cancel(answer) = &self.then else {
            return ScreenAction::None;
        };
        let result = match answer.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return ScreenAction::None,
            Err(TryRecvError::Disconnected) => Err(ReportSendError::Generic),
        };
        let closed = self.closed.clone();
        match result {
            Ok(()) => {
                // `clearDraft`.
                context().set_draft(None);
                closed.set(true);
                ScreenAction::Replace(Box::new(Self::sent(closed)))
            }
            Err(error) => {
                melon_base::warn!("Encountered error while sending abuse report: {error}");
                let message = send_error_message(&error);
                ScreenAction::Replace(Box::new(Self::failed(message, closed)))
            }
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(()) => self.press(ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(()) => self.press(ctx),
            _ => ScreenAction::None,
        }
    }

    /// `shouldCloseOnEsc`: only once done, and the button is on.
    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        let closes = !self.dots && self.disable_ticks == 0;
        Some(if closes {
            self.close()
        } else {
            ScreenAction::None
        })
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        draw_centered(ui, &self.title_text, center, TITLE_Y, [1.0; 4]);
        let mut y = MESSAGE_Y;
        if self.dots {
            let millis = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis());
            let step = (millis / DOTS_STEP_MS % 4).saturating_as::<usize>();
            ui.centered(DOTS[step], center, y, DIM_GRAY);
            y += LINE_HEIGHT + 3.0;
        }
        for line in &self.lines {
            draw_centered(ui, line, center, y, [1.0; 4]);
            y += LINE_HEIGHT;
        }
        self.widgets.draw(ui);
    }
}
