//! `RealmsTermsScreen`: the Realms terms to agree to before joining (error 6002).

use std::sync::Arc;

use melon_protocol::component::{Component, Style};
use melon_services::realms::RealmsClient;
use melon_services::realms::dto::RealmsServer;

use super::common::screen::{COLOR_LINK, COLOR_LINK_HOVER, rgb3, row};
use super::common::session::Realms;
use super::common::util::{Pending, supply_async};
use super::connect::server_details_screen;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::StyledText;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};

/// `CommonLinks.REALMS_TERMS`.
pub const REALMS_TERMS_URL: &str = "https://aka.ms/MinecraftRealmsTerms";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Agree,
    Disagree,
}

/// `RealmsTermsScreen`.
pub struct RealmsTermsScreen {
    session: Arc<Realms>,
    server: RealmsServer,
    widgets: WidgetSet<Id>,
    /// `agreeToTos` in flight.
    agreeing: Option<Pending<()>>,
    title: String,
    /// `TERMS_STATIC_TEXT` and `TERMS_LINK_TEXT` (a space, then the underlined sentence).
    sentence: String,
    link: StyledText,
    width: f32,
    mouse: (f32, f32),
}

impl RealmsTermsScreen {
    /// `new RealmsTermsScreen(lastScreen, realmsServer)`.
    #[must_use]
    pub fn new(session: Arc<Realms>, server: RealmsServer) -> Self {
        Self {
            session,
            server,
            widgets: WidgetSet::new()
                .with_button(
                    Id::Agree,
                    Button::sized("mco.terms.buttons.agree", 0.0, BUTTON_H),
                )
                .with_button(
                    Id::Disagree,
                    Button::sized("mco.terms.buttons.disagree", 0.0, BUTTON_H),
                ),
            agreeing: None,
            title: String::new(),
            sentence: String::new(),
            link: StyledText::default(),
            width: 0.0,
            mouse: (-1.0, -1.0),
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            // `agreedToTos`, off the GUI thread.
            Id::Agree => {
                if self.agreeing.is_none() {
                    self.agreeing = Some(supply_async(
                        &self.session.client(),
                        "Couldn't agree to TOS",
                        RealmsClient::agree_to_tos,
                    ));
                }
                ScreenAction::None
            }
            Id::Disagree => ScreenAction::Back,
        }
    }

    /// The link's area: `x1..=x2`, `y1..=y2` as `extractRenderState` computes `onLink`.
    fn on_link(&self, ui_font_widths: (f32, f32)) -> bool {
        let (sentence_w, link_w) = ui_font_widths;
        let x1 = (self.width / 2.0).floor() - 121.0 + sentence_w;
        let y1 = row(5);
        let x2 = x1 + link_w + 1.0;
        let y2 = y1 + 1.0 + 9.0;
        let (x, y) = self.mouse;
        x1 <= x && x <= x2 && y1 <= y && y <= y2
    }
}

impl Screen for RealmsTermsScreen {
    /// `init`: Agree at `width / 4`, Disagree at `width / 2 + 4`, each `width / 4 - 2` wide on
    /// `row(12)`.
    fn resize(&mut self, ctx: &ScreenContext) {
        self.width = ctx.width();
        ctx.lang.get("mco.terms.title").clone_into(&mut self.title);
        ctx.lang
            .get("mco.terms.sentence.1")
            .clone_into(&mut self.sentence);
        let link = Component::text(" ").append(
            Component::translatable("mco.terms.sentence.2", Vec::new()).with_style(Style {
                underlined: Some(true),
                ..Style::default()
            }),
        );
        self.link = StyledText::from_component(&link, ctx.lang);
        let column_w = (self.width / 4.0).floor() - 2.0;
        for (id, x) in [
            (Id::Agree, (self.width / 4.0).floor()),
            (Id::Disagree, (self.width / 2.0).floor() + 4.0),
        ] {
            let button = self.widgets.button_mut(id);
            button.w = column_w;
            button.x = x;
            button.y = row(12);
        }
    }

    fn poll(&mut self) -> ScreenAction {
        match self.agreeing.as_mut().and_then(Pending::poll) {
            Some(Ok(())) => ScreenAction::Replace(Box::new(server_details_screen(
                &self.session,
                self.server.clone(),
            ))),
            Some(Err(_)) => {
                self.agreeing = None;
                ScreenAction::None
            }
            None => ScreenAction::None,
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    /// A click on the link copies it and opens it (`mouseClicked` with `onLink`).
    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        self.mouse = (x, y);
        let font = &ctx.assets.font;
        let widths = (
            font.text_width(&self.sentence),
            crate::text::width(font, &self.link),
        );
        if self.on_link(widths) {
            if let Err(error) = open::that(REALMS_TERMS_URL) {
                melon_base::warn!("Couldn't open {REALMS_TERMS_URL}: {error}");
            }
            return ScreenAction::Clipboard(REALMS_TERMS_URL.to_owned());
        }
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

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        ui.centered(&self.title, center, 17.0, [1.0; 4]);
        let x = center - 120.0;
        ui.text(&self.sentence, x, row(5), [1.0; 4]);
        let sentence_w = ui.text_width(&self.sentence);
        let link_w = ui.styled_width(&self.link);
        let color = if self.on_link((sentence_w, link_w)) {
            COLOR_LINK_HOVER
        } else {
            COLOR_LINK
        };
        ui.styled(&self.link, x + sentence_w, row(5), rgb3(color));
        self.widgets.draw(ui);
    }
}
