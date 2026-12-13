//! What `RealmsAvailability.Result.createErrorScreen` opens when Realms can't be used:
//! `RealmsClientOutdatedScreen`, `RealmsParentalConsentScreen`, or an error screen.

use melon_services::realms::{AvailabilityResult, AvailabilityType};
use miraculix::cast::Cast;

use super::common::error::RealmsGenericErrorScreen;
use super::common::screen::{COLOR_RED, confirm_link};
use super::common::text::{RealmsText, colored, key_component, key_with};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, StyledText};
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use melon_protocol::component::Component;

/// `CommonLinks.GDPR`.
pub const GDPR_URL: &str = "https://aka.ms/MinecraftGDPR";
/// `HeaderAndFooterLayout.CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;

/// `RealmsAvailability.Result.createErrorScreen(lastScreen)`: `None` on success. `snapshot`
/// is `SharedConstants.getCurrentVersion().stable()`'s opposite, `version` the game's name.
#[must_use]
pub fn error_screen(
    result: &AvailabilityResult,
    version: &str,
    snapshot: bool,
) -> Option<Box<dyn Screen>> {
    Some(match result.kind {
        AvailabilityType::Success => return None,
        AvailabilityType::IncompatibleClient => {
            Box::new(RealmsClientOutdatedScreen::new(version, snapshot))
        }
        AvailabilityType::NeedsParentalConsent => Box::new(RealmsParentalConsentScreen::new()),
        AvailabilityType::AuthenticationError => Box::new(RealmsGenericErrorScreen::new(
            "mco.error.invalid.session.title",
            "mco.error.invalid.session.message",
        )),
        AvailabilityType::UnexpectedError => match &result.error {
            Some(error) => Box::new(RealmsGenericErrorScreen::service(error)),
            None => Box::new(RealmsGenericErrorScreen::generic(
                "mco.errorMessage.connectionFailure",
            )),
        },
    })
}

/// Centred lines from `top`, 9 apart.
fn draw_centered(ui: &mut Ui, lines: &[StyledText], center: f32, top: f32) {
    for (i, line) in lines.iter().enumerate() {
        let width = ui.styled_width(line);
        let y = top + i.nearest_as::<f32>() * 9.0;
        ui.styled(line, center - (width / 2.0).floor(), y, [1.0; 3]);
    }
}

fn lines_height(lines: &[StyledText]) -> f32 {
    lines.len().nearest_as::<f32>() * 9.0
}

/// `RealmsClientOutdatedScreen`: the red title in the header, the message, Back.
pub struct RealmsClientOutdatedScreen {
    message: RealmsText,
    title: StyledText,
    lines: Vec<StyledText>,
    back: WidgetSet<()>,
    width: f32,
    message_y: f32,
}

impl RealmsClientOutdatedScreen {
    /// `new RealmsClientOutdatedScreen(lastScreen)`.
    #[must_use]
    pub fn new(version: &str, snapshot: bool) -> Self {
        // `INCOMPATIBLE_CLIENT_VERSION`, in red.
        let version = colored(Component::text(version.to_owned()), COLOR_RED);
        // `getErrorMessage`.
        let key = if snapshot {
            "mco.client.unsupported.snapshot.version"
        } else {
            "mco.client.outdated.stable.version"
        };
        Self {
            message: key_with(key, vec![version]).into(),
            title: StyledText::default(),
            lines: Vec::new(),
            back: WidgetSet::new()
                .with_button((), Button::sized("gui.back", WIDE_BUTTON_W, BUTTON_H)),
            width: 0.0,
            message_y: 0.0,
        }
    }
}

impl Screen for RealmsClientOutdatedScreen {
    /// `init`: `addTitleHeader`, the message in the contents, Back 200 wide in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let layout = HeaderFooter::DEFAULT;
        self.title = StyledText::from_component(
            &colored(key_component("mco.client.incompatible.title"), COLOR_RED),
            ctx.lang,
        );
        self.lines = text::wrap(&ctx.assets.font, &self.message.styled(ctx.lang), width);
        self.message_y = (layout.top() + CONTENT_MARGIN_TOP)
            .min(layout.bottom(height) - lines_height(&self.lines));
        self.back.set_position(
            (),
            (width / 2.0).floor() - WIDE_BUTTON_W / 2.0,
            layout.footer_button_y(height),
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.back.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.back.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.back.click(x, y) {
            Some(()) => {
                ctx.click();
                ScreenAction::Back
            }
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.back.key(&event) {
            KeyResult::Pressed(()) => {
                ctx.click();
                ScreenAction::Back
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let title_y = HeaderFooter::DEFAULT.title_y();
        draw_centered(ui, std::slice::from_ref(&self.title), center, title_y);
        draw_centered(ui, &self.lines, center, self.message_y);
        self.back.draw(ui);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConsentButton {
    PrivacyInfo,
    Back,
}

/// `RealmsParentalConsentScreen`: the message, Privacy Information (the GDPR link) and Back,
/// centred.
pub struct RealmsParentalConsentScreen {
    lines: Vec<StyledText>,
    widgets: WidgetSet<ConsentButton>,
    width: f32,
    top: f32,
}

impl Default for RealmsParentalConsentScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl RealmsParentalConsentScreen {
    /// `SPACING`.
    const SPACING: f32 = 15.0;

    /// `new RealmsParentalConsentScreen(lastScreen)`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            lines: Vec::new(),
            widgets: WidgetSet::new()
                .with_button(
                    ConsentButton::PrivacyInfo,
                    Button::sized("mco.account.privacy.info.button", BUTTON_W, BUTTON_H),
                )
                .with_button(
                    ConsentButton::Back,
                    Button::sized("gui.back", BUTTON_W, BUTTON_H),
                ),
            width: 0.0,
            top: 0.0,
        }
    }

    fn press(button: ConsentButton, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match button {
            ConsentButton::PrivacyInfo => ScreenAction::open(confirm_link(GDPR_URL)),
            ConsentButton::Back => ScreenAction::Back,
        }
    }
}

impl Screen for RealmsParentalConsentScreen {
    /// `init` / `repositionElements`: the text `width - 15` wide, 15 above the buttons (8
    /// apart), the column centred on the screen.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let message =
            StyledText::from_component(&key_component("mco.account.privacy.information"), ctx.lang);
        self.lines = text::wrap(&ctx.assets.font, &message, width - Self::SPACING);
        let h = lines_height(&self.lines) + Self::SPACING + BUTTON_H;
        self.top = ((height - h) / 2.0).floor();
        self.widgets.centered_row(
            &[ConsentButton::PrivacyInfo, ConsentButton::Back],
            width,
            self.top + h - BUTTON_H,
            8.0,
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
            Some(button) => Self::press(button, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(button) => Self::press(button, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        draw_centered(ui, &self.lines, (self.width / 2.0).floor(), self.top);
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::{RealmsError, RealmsServiceError};

    #[test]
    fn only_failures_open_a_screen() {
        assert!(
            error_screen(
                &AvailabilityResult::of(AvailabilityType::Success),
                "26.4",
                false
            )
            .is_none()
        );
        for kind in [
            AvailabilityType::IncompatibleClient,
            AvailabilityType::NeedsParentalConsent,
            AvailabilityType::AuthenticationError,
            AvailabilityType::UnexpectedError,
        ] {
            assert!(error_screen(&AvailabilityResult::of(kind), "26.4", false).is_some());
        }
        let unexpected =
            AvailabilityResult::unexpected(RealmsServiceError::new(RealmsError::service_busy()));
        assert!(error_screen(&unexpected, "26.4", true).is_some());
    }

    #[test]
    fn the_outdated_message_depends_on_the_release_type() {
        let lang = melon_assets::i18n::Lang::from_pairs(&[
            ("mco.client.outdated.stable.version", "Old %s"),
            ("mco.client.unsupported.snapshot.version", "Snapshot %s"),
        ]);
        assert_eq!(
            RealmsClientOutdatedScreen::new("26.4", false)
                .message
                .plain(&lang),
            "Old 26.4"
        );
        assert_eq!(
            RealmsClientOutdatedScreen::new("26.5-snapshot", true)
                .message
                .plain(&lang),
            "Snapshot 26.5-snapshot"
        );
    }
}
