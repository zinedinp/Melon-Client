//! `RealmsEditInviteCodeScreen`: an invite code turned on or off and given a new expiration.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use melon_services::realms::dto::InviteCode;
use melon_services::realms::{RealmsClient, RealmsServiceError};
use miraculix::cast::Cast;

use super::super::common::FlowDone;
use super::super::common::error::RealmsGenericErrorScreen;
use super::super::common::screen::{COLOR_LIGHT_GRAY, rgb};
use super::super::common::util::{Pending, supply_async};
use super::expiration::InviteCodeExpiration;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::options::{on_off_label, value_label};
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::slider::Slider;
use crate::widgets::{Ui, Widget};

/// `RealmsEditInviteCodeScreen.SPACING`, `ACTIVE_BUTTON_WIDTH`, `CONTENT_WIDTH`,
/// `CODE_COLUMN_WIDTH`, `FOOTER_HEIGHT`.
const SPACING: f32 = 8.0;
const ACTIVE_BUTTON_WIDTH: f32 = 100.0;
const CONTENT_WIDTH: f32 = 308.0;
const CODE_COLUMN_WIDTH: f32 = 200.0;
const FOOTER_HEIGHT: f32 = 64.0;
/// `HeaderAndFooterLayout.CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;
/// The code column: the code, 4, the expiry.
const CODE_COLUMN_HEIGHT: f32 = LINE_HEIGHT + 4.0 + LINE_HEIGHT;
/// `EXPIRATION_DATE_LABEL`, `ACTIVE_LABEL`.
const EXPIRATION_DATE_LABEL: &str = "mco.configure.world.invite_codes.edit.expiration_date";
const ACTIVE_LABEL: &str = "mco.configure.world.invite_codes.edit.active";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Active,
    Copy,
    Delete,
    Save,
    Back,
}

/// `RealmsEditInviteCodeScreen`.
pub struct RealmsEditInviteCodeScreen {
    client: Arc<RealmsClient>,
    realm_id: i64,
    code: InviteCode,
    /// `active`.
    active: bool,
    /// `expiration`, `expirationChanged`.
    expiration: InviteCodeExpiration,
    expiration_changed: bool,
    /// `setControlsActive`.
    controls_active: bool,
    /// `parentScreen.refreshInviteCodes()` once saved or deleted.
    refresh: FlowDone,
    call: Option<Pending<()>>,
    widgets: WidgetSet<Id>,
    slider: Slider,
    /// The expiry text, made once (`getExpiresLabel`).
    expires: String,
    content: (f32, f32),
    width: f32,
}

impl RealmsEditInviteCodeScreen {
    /// `new RealmsEditInviteCodeScreen(parentScreen, realmId, inviteCode)`: `refresh` fires
    /// when the code changed.
    #[must_use]
    pub fn new(
        client: Arc<RealmsClient>,
        realm_id: i64,
        code: InviteCode,
        refresh: FlowDone,
    ) -> Self {
        let expiration = code
            .expiration_date
            .map_or(InviteCodeExpiration::Never, |date| {
                InviteCodeExpiration::closest_to(date, SystemTime::now())
            });
        let steps = (InviteCodeExpiration::ALL.len() - 1).saturating_as::<u32>();
        let button = |key: &'static str| Button::sized(key, BUTTON_W, BUTTON_H);
        let mut screen = Self {
            client,
            realm_id,
            active: code.enabled,
            code,
            expiration,
            expiration_changed: false,
            controls_active: true,
            refresh,
            call: None,
            widgets: WidgetSet::new()
                .with_button(Id::Active, Button::sized("", ACTIVE_BUTTON_WIDTH, BUTTON_H))
                .with_button(Id::Copy, button("mco.configure.world.invite_codes.copy"))
                .with_button(
                    Id::Delete,
                    button("mco.configure.world.invite_codes.delete"),
                )
                .with_button(Id::Save, button("gui.done"))
                .with_button(Id::Back, button("gui.back")),
            slider: Slider::new(
                steps,
                expiration.ordinal().saturating_as::<u32>(),
                CONTENT_WIDTH,
                BUTTON_H,
            ),
            expires: String::new(),
            content: (0.0, 0.0),
            width: 0.0,
        };
        screen.set_controls_active(true);
        screen
    }

    /// `setControlsActive`.
    fn set_controls_active(&mut self, active: bool) {
        self.controls_active = active;
        for id in [Id::Active, Id::Delete, Id::Save, Id::Back] {
            self.widgets.set_enabled(id, active);
        }
    }

    /// `expirationSlider.active`.
    fn slider_active(&self) -> bool {
        self.controls_active && self.active
    }

    /// `ExpirationSlider.applyValue`: snapped to a value; a new one counts as changed.
    fn apply_slider(&mut self) {
        let selected = InviteCodeExpiration::by_ordinal(self.slider.step().wrapping_as::<usize>());
        if selected != self.expiration {
            self.expiration = selected;
            self.expiration_changed = true;
        }
    }

    /// `onSave`: back at once without a change, else `updateInviteCode`.
    fn save(&mut self) -> ScreenAction {
        if self.active == self.code.enabled && !self.expiration_changed {
            return ScreenAction::Back;
        }
        let expiration = InviteCodeExpiration::resolve_expiration_date(
            self.code.expiration_date,
            self.expiration,
            self.expiration_changed,
            SystemTime::now(),
        );
        let (realm_id, code, active) = (self.realm_id, self.code.code.clone(), self.active);
        self.start("Couldn't update invite code", move |client| {
            client.update_invite_code(realm_id, &code, active, expiration)
        });
        ScreenAction::None
    }

    fn start(
        &mut self,
        what: &'static str,
        call: impl FnOnce(&RealmsClient) -> Result<(), RealmsServiceError> + Send + 'static,
    ) {
        self.set_controls_active(false);
        self.call = Some(supply_async(&self.client, what, call));
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Active => {
                // `setActive`: the cycle button's value, the slider follows.
                self.active = !self.active;
                ScreenAction::None
            }
            Id::Copy => ScreenAction::Clipboard(self.code.code.clone()),
            Id::Delete => {
                let code = self.code.code.clone();
                self.start("Couldn't delete invite code", move |client| {
                    client.delete_invite_code(&code)
                });
                ScreenAction::None
            }
            Id::Save => self.save(),
            Id::Back => self.close(),
        }
    }

    /// `onClose`: only while Back is active.
    fn close(&self) -> ScreenAction {
        if self.controls_active {
            ScreenAction::Back
        } else {
            ScreenAction::None
        }
    }
}

/// `getExpiresLabel`'s date: `FormatStyle.SHORT`.
fn short_date(date: SystemTime) -> String {
    let millis = match date.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_millis().saturating_as::<i64>(),
        Err(before) => -before.duration().as_millis().saturating_as::<i64>(),
    };
    melon_net::singleplayer::datetime::short(millis)
}

impl Screen for RealmsEditInviteCodeScreen {
    /// `init`: the code and its expiry beside Active, the slider under them; Copy, Delete,
    /// Done and Back two by two in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let lang = ctx.lang;
        self.expires = match self.code.expiration_date {
            None => lang.format(
                "mco.configure.world.invite_codes.edit.expires",
                &[lang.get(InviteCodeExpiration::Never.label_key())],
            ),
            Some(date) => lang.format(
                "mco.configure.world.invite_codes.edit.expires",
                &[short_date(date).as_str()],
            ),
        };
        let layout = HeaderFooter::new(HeaderFooter::DEFAULT.header, FOOTER_HEIGHT);
        let x = ((width - CONTENT_WIDTH) / 2.0).floor();
        let y = layout.top() + CONTENT_MARGIN_TOP;
        self.content = (x, y);
        let active_y = y + ((CODE_COLUMN_HEIGHT - BUTTON_H) / 2.0).trunc();
        self.widgets
            .set_position(Id::Active, x + CODE_COLUMN_WIDTH + SPACING, active_y);
        // The top row: the code column's row, the spacer's empty row, 8 between them.
        self.slider.x = x;
        self.slider.y = y + CODE_COLUMN_HEIGHT + SPACING + SPACING;
        let footer_top = layout.footer_y(height, BUTTON_H * 2.0 + SPACING);
        let footer_x = ((width - CONTENT_WIDTH) / 2.0).floor();
        self.widgets
            .row(&[Id::Copy, Id::Delete], footer_x, footer_top, SPACING);
        self.widgets.row(
            &[Id::Save, Id::Back],
            footer_x,
            footer_top + BUTTON_H + SPACING,
            SPACING,
        );
    }

    /// The call's answer: the codes screen refreshed, or the error over this one.
    fn poll(&mut self) -> ScreenAction {
        let Some(answer) = self.call.as_mut().and_then(Pending::poll) else {
            return ScreenAction::None;
        };
        self.call = None;
        match answer {
            Ok(()) => {
                self.refresh.finish();
                ScreenAction::Back
            }
            Err(error) => {
                self.set_controls_active(true);
                ScreenAction::open(RealmsGenericErrorScreen::service(&error))
            }
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
        self.slider.update_hover(x, y);
        if self.slider.drag(x) {
            self.apply_slider();
        }
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        if self.slider.release() {
            self.apply_slider();
        }
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or_else(|| {
                self.slider_active()
                    .then(|| Widget::cursor(&self.slider))
                    .flatten()
            })
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        if self.slider_active() && self.slider.press(x, y).is_some() {
            self.apply_slider();
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(self.close())
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let lang = ui.lang;
        ui.title(
            lang.get("mco.configure.world.invite_codes.edit.title"),
            HeaderFooter::DEFAULT.title_y(),
        );
        let (x, y) = self.content;
        let code = ui.ellipsize(&self.code.code, CODE_COLUMN_WIDTH);
        ui.text(&code, x, y, [1.0; 4]);
        let expires = ui.ellipsize(&self.expires, CODE_COLUMN_WIDTH);
        ui.text(&expires, x, y + LINE_HEIGHT + 4.0, rgb(COLOR_LIGHT_GRAY));
        let active_label = on_off_label(lang, ACTIVE_LABEL, self.active);
        let slider_label = value_label(
            lang,
            EXPIRATION_DATE_LABEL,
            lang.get(self.expiration.label_key()),
        );
        if self.slider_active() {
            self.slider.draw_labeled(ui, &slider_label);
        } else {
            self.slider.draw_labeled(ui, "");
            let text_w = ui.text_width(&slider_label);
            let tx = (self.slider.x + (self.slider.w - text_w) / 2.0).round();
            let ty = (self.slider.y + (self.slider.h - 8.0) / 2.0).round();
            // An inactive widget's label: `-6250336`.
            ui.text(&slider_label, tx, ty, rgb(COLOR_LIGHT_GRAY));
        }
        self.widgets
            .draw_with(ui, |id| (id == Id::Active).then(|| active_label.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn screen(code: InviteCode) -> RealmsEditInviteCodeScreen {
        let realms = super::super::super::common::session::testing::realms();
        RealmsEditInviteCodeScreen::new(realms.client(), 7, code, FlowDone::new())
    }

    #[test]
    fn the_slider_starts_at_the_closest_expiration() {
        let never = screen(InviteCode {
            code: "abc".into(),
            expiration_date: None,
            enabled: true,
        });
        assert_eq!(never.expiration, InviteCodeExpiration::Never);
        assert_eq!(never.slider.step(), 6);
        let soon = screen(InviteCode {
            code: "abc".into(),
            expiration_date: Some(SystemTime::now() + Duration::from_hours(5)),
            enabled: false,
        });
        assert_eq!(soon.expiration, InviteCodeExpiration::SixHours);
        assert!(
            !soon.slider_active(),
            "an inactive code's expiration is fixed"
        );
    }

    #[test]
    fn saving_without_changes_just_goes_back() {
        let mut screen = screen(InviteCode {
            code: "abc".into(),
            expiration_date: None,
            enabled: true,
        });
        assert!(matches!(screen.save(), ScreenAction::Back));
        assert!(screen.call.is_none());
        screen.slider.set_step(6);
        screen.apply_slider();
        assert!(!screen.expiration_changed, "the same value");
        screen.slider.set_step(1);
        screen.apply_slider();
        assert!(screen.expiration_changed);
        assert_eq!(screen.expiration, InviteCodeExpiration::OneHour);
        assert!(matches!(screen.save(), ScreenAction::None));
        assert!(!screen.controls_active, "everything off while it saves");
        assert!(matches!(screen.close(), ScreenAction::None));
    }
}
