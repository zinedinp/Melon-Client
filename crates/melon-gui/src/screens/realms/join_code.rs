//! `AbstractRealmsCodeScreen` and `RealmsJoinRealmWithCodeScreen`: an invite code redeemed.

use std::sync::Arc;

use super::common::FlowDone;
use super::common::screen::{COLOR_LIGHT_GRAY, COLOR_RED, rgb};
use super::common::session::Realms;
use super::common::util::{Pending, supply_async};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, HeaderFooter, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};

/// `HeaderAndFooterLayout.CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;
/// The edit box's and the buttons' width.
const WIDTH: f32 = 200.0;

/// `AbstractRealmsCodeScreen.extractMenuBackground` and `extractRenderState`: the menu
/// background, the list background between header and footer, and their separators.
pub(crate) fn draw_code_background(ui: &mut Ui, layout: HeaderFooter) {
    ui.menu_background();
    let bottom = layout.bottom(ui.height);
    ui.list_background(layout.top(), bottom);
}

/// What the code screen says under its button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Message {
    /// `VALIDATING_CODE_TEXT`, white.
    Validating,
    /// `INVALID_CODE_TEXT`, red.
    Invalid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Code,
    Join,
    Back,
}

/// `RealmsJoinRealmWithCodeScreen`.
pub struct RealmsJoinRealmWithCodeScreen {
    session: Arc<Realms>,
    /// `onJoin`: the main screen again, reset.
    on_join: FlowDone,
    widgets: WidgetSet<Id>,
    redeeming: Option<Pending<()>>,
    message: Option<Message>,
    width: f32,
    content_top: f32,
}

impl RealmsJoinRealmWithCodeScreen {
    /// `new RealmsJoinRealmWithCodeScreen(lastScreen, onJoin)`: `on_join` fires once the code
    /// is redeemed, and this screen goes back.
    #[must_use]
    pub fn new(session: Arc<Realms>, on_join: FlowDone) -> Self {
        let mut join = Button::sized("mco.selectServer.joinCode.select", WIDTH, BUTTON_H);
        join.enabled = false;
        let mut widgets = WidgetSet::new()
            .with_field(
                Id::Code,
                EditBox::new("mco.selectServer.joinCode.hint", WIDTH, BUTTON_H),
            )
            .with_button(Id::Join, join)
            .with_button(Id::Back, Button::sized("gui.back", WIDE_BUTTON_W, BUTTON_H));
        widgets.focus(Id::Code);
        Self {
            session,
            on_join,
            widgets,
            redeeming: None,
            message: None,
            width: 0.0,
            content_top: 0.0,
        }
    }

    fn code(&self) -> String {
        self.widgets.field(Id::Code).value().trim().to_owned()
    }

    /// `joinRealm`: the code redeemed off the GUI thread.
    fn join(&mut self) -> ScreenAction {
        let code = self.code();
        if code.is_empty() || self.redeeming.is_some() {
            return ScreenAction::None;
        }
        self.widgets.set_enabled(Id::Join, false);
        self.message = Some(Message::Validating);
        self.redeeming = Some(supply_async(
            &self.session.client(),
            "Couldn't redeem invite code",
            move |client| client.redeem_invite_code(&code),
        ));
        ScreenAction::None
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Join => self.join(),
            Id::Back => ScreenAction::Back,
            Id::Code => ScreenAction::None,
        }
    }
}

impl Screen for RealmsJoinRealmWithCodeScreen {
    /// `init`: the title header; the labelled code box and Join 8 apart in the contents; Back
    /// 200 wide in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let layout = HeaderFooter::DEFAULT;
        // The label, 4, the box; 8; the button.
        let content_h = 9.0 + 4.0 + BUTTON_H + 8.0 + BUTTON_H;
        self.content_top =
            (layout.top() + CONTENT_MARGIN_TOP).min(layout.bottom(height) - content_h);
        let left = ((width - WIDTH) / 2.0).floor();
        self.widgets
            .set_position(Id::Code, left, self.content_top + 13.0);
        self.widgets
            .set_position(Id::Join, left, self.content_top + 13.0 + BUTTON_H + 8.0);
        self.widgets
            .set_position(Id::Back, left, layout.footer_button_y(height));
    }

    fn poll(&mut self) -> ScreenAction {
        match self.redeeming.as_mut().and_then(Pending::poll) {
            None => ScreenAction::None,
            Some(Ok(())) => {
                self.redeeming = None;
                self.on_join.finish();
                ScreenAction::Back
            }
            // `onJoinFailure`.
            Some(Err(_)) => {
                self.redeeming = None;
                let has_code = !self.code().is_empty();
                self.widgets.set_enabled(Id::Join, has_code);
                self.message = Some(Message::Invalid);
                ScreenAction::None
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
            Some(id @ (Id::Join | Id::Back)) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        // `setEditable(false)` while the code is checked.
        if self.redeeming.is_some() && self.widgets.focused() == Some(Id::Code) {
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            KeyResult::Edited(Id::Code) => {
                // `setResponder`: Join needs a code; the message goes.
                let has_code = !self.code().is_empty();
                self.widgets.set_enabled(Id::Join, has_code);
                self.message = None;
                ScreenAction::None
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        let layout = HeaderFooter::DEFAULT;
        draw_code_background(ui, layout);
        let title = ui.tr("mco.selectServer.joinCode.title");
        ui.title(title, layout.title_y());
        let left = ((self.width - WIDTH) / 2.0).floor();
        let label = ui.tr("mco.selectServer.joinCode");
        ui.text(label, left, self.content_top, rgb(COLOR_LIGHT_GRAY));
        self.widgets.draw(ui);
        if let Some(message) = self.message {
            let (key, color) = match message {
                Message::Validating => ("mco.selectServer.joinCode.validating", [1.0; 4]),
                Message::Invalid => ("mco.selectServer.joinCode.invalid", rgb(COLOR_RED)),
            };
            let join = self.widgets.button(Id::Join);
            let text = ui.tr(key);
            ui.centered(
                text,
                (self.width / 2.0).floor(),
                join.y + join.h + 8.0,
                color,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::realms::common::session::testing;

    #[test]
    fn join_needs_a_code() {
        let mut screen = RealmsJoinRealmWithCodeScreen::new(testing::realms(), FlowDone::new());
        assert!(!screen.widgets.button(Id::Join).enabled);
        assert!(matches!(screen.join(), ScreenAction::None));
        assert!(
            screen.redeeming.is_none(),
            "nothing redeemed without a code"
        );
        assert_eq!(screen.message, None);
    }
}
