//! `RealmsInviteScreen`: a player invited by name.

use std::sync::Arc;

use melon_services::realms::RealmsClient;
use melon_services::realms::dto::{PlayerInfo, RealmsServer};

use super::super::common::Inbox;
use super::super::common::screen::{COLOR_LIGHT_GRAY, COLOR_RED, rgb};
use super::super::common::util::{Pending, supply_async};
use super::model::Message;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::font::LINE_HEIGHT;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::edit_box::EditBox;
use crate::widgets::layout::{BUTTON_H, HeaderFooter, SPACING, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};

/// `HeaderAndFooterLayout.CONTENT_MARGIN_TOP`.
const CONTENT_MARGIN_TOP: f32 = 30.0;
/// `CommonLayouts.labeledElement`: the label, 4, the box.
const LABEL_OFFSET: f32 = LINE_HEIGHT + 4.0;

/// What the screen says under Invite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteMessage {
    /// `INVITING_PLAYER_TEXT`, light gray.
    Inviting,
    /// `NO_SUCH_PLAYER_ERROR_TEXT`, red.
    NoSuchPlayer,
    /// `DUPLICATE_PLAYER_TEXT`, red.
    Duplicate,
}

impl InviteMessage {
    fn key(self) -> &'static str {
        match self {
            Self::Inviting => "mco.configure.world.players.inviting",
            Self::NoSuchPlayer => "mco.configure.world.players.error",
            Self::Duplicate => "mco.configure.world.players.invite.duplicate",
        }
    }

    fn color(self) -> u32 {
        match self {
            Self::Inviting => COLOR_LIGHT_GRAY,
            Self::NoSuchPlayer | Self::Duplicate => COLOR_RED,
        }
    }
}

/// `onInvite`'s checks before the call: a blank name or one invited already.
#[must_use]
pub fn check_name(name: &str, players: &[PlayerInfo]) -> Option<InviteMessage> {
    if name.trim().is_empty() {
        Some(InviteMessage::NoSuchPlayer)
    } else if players
        .iter()
        .any(|player| player.name.to_lowercase() == name.to_lowercase())
    {
        Some(InviteMessage::Duplicate)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Name,
    Invite,
    Back,
}

/// `RealmsInviteScreen`.
pub struct RealmsInviteScreen {
    client: Arc<RealmsClient>,
    server_id: i64,
    players: Vec<PlayerInfo>,
    /// `configureScreen.invitePlayer`'s answer goes here.
    configure: Inbox<Message>,
    widgets: WidgetSet<Id>,
    inviting: Option<Pending<Vec<PlayerInfo>>>,
    message: Option<InviteMessage>,
    width: f32,
    content_top: f32,
}

impl RealmsInviteScreen {
    /// `new RealmsInviteScreen(configureScreen, serverData)`.
    #[must_use]
    pub fn new(
        client: Arc<RealmsClient>,
        server: &RealmsServer,
        configure: Inbox<Message>,
    ) -> Self {
        let mut widgets = WidgetSet::new()
            .with_field(
                Id::Name,
                EditBox::new("mco.configure.world.invite.profile.name", 200.0, BUTTON_H),
            )
            .with_button(
                Id::Invite,
                Button::sized("mco.configure.world.buttons.invite", 200.0, BUTTON_H),
            )
            .with_button(Id::Back, Button::sized("gui.back", WIDE_BUTTON_W, BUTTON_H));
        widgets.focus(Id::Name);
        Self {
            client,
            server_id: server.id,
            players: server.players.clone(),
            configure,
            widgets,
            inviting: None,
            message: None,
            width: 0.0,
            content_top: 0.0,
        }
    }

    /// `onInvite`.
    fn invite(&mut self) -> ScreenAction {
        if self.inviting.is_some() {
            return ScreenAction::None;
        }
        let value = self.widgets.field(Id::Name).value();
        if let Some(message) = check_name(&value, &self.players) {
            self.message = Some(message);
            return ScreenAction::None;
        }
        let name = value.trim().to_owned();
        let server_id = self.server_id;
        self.widgets.set_enabled(Id::Invite, false);
        self.message = Some(InviteMessage::Inviting);
        self.inviting = Some(supply_async(
            &self.client,
            "Couldn't invite user",
            move |client| client.invite(server_id, &name),
        ));
        ScreenAction::None
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Invite => self.invite(),
            Id::Back => ScreenAction::Back,
            Id::Name => ScreenAction::None,
        }
    }
}

impl Screen for RealmsInviteScreen {
    /// `init`: the title header; the labelled name box and Invite 8 apart; Back in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let layout = HeaderFooter::DEFAULT;
        self.content_top = layout.top() + CONTENT_MARGIN_TOP;
        let x = ((width - 200.0) / 2.0).floor();
        self.widgets
            .set_position(Id::Name, x, self.content_top + LABEL_OFFSET);
        self.widgets.set_position(
            Id::Invite,
            x,
            self.content_top + LABEL_OFFSET + BUTTON_H + SPACING,
        );
        self.widgets.set_position(
            Id::Back,
            ((width - WIDE_BUTTON_W) / 2.0).floor(),
            layout.footer_button_y(height),
        );
    }

    /// The invite's answer: back to the configure screen with the players, or the error
    /// (`invitePlayer` returning false).
    fn poll(&mut self) -> ScreenAction {
        let Some(answer) = self.inviting.as_mut().and_then(Pending::poll) else {
            return ScreenAction::None;
        };
        self.inviting = None;
        self.widgets.set_enabled(Id::Invite, true);
        if let Ok(players) = answer {
            self.configure.send(Message::Players(players));
            self.configure.send(Message::StateChanged);
            ScreenAction::Back
        } else {
            self.message = Some(InviteMessage::NoSuchPlayer);
            ScreenAction::None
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
            Some(id) => self.press(id, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        // `profileName.setEditable(false)` while inviting.
        if self.inviting.is_some() && self.widgets.focused() == Some(Id::Name) {
            return ScreenAction::None;
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(ScreenAction::Back)
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let lang = ui.lang;
        let layout = HeaderFooter::DEFAULT;
        ui.title(
            lang.get("mco.configure.world.buttons.invite"),
            layout.title_y(),
        );
        let name = self.widgets.field(Id::Name);
        ui.text(
            lang.get("mco.configure.world.invite.profile.name"),
            name.x,
            self.content_top,
            rgb(COLOR_LIGHT_GRAY),
        );
        self.widgets.draw(ui);
        if let Some(message) = self.message {
            let invite = self.widgets.button(Id::Invite);
            ui.centered(
                lang.get(message.key()),
                (self.width / 2.0).floor(),
                invite.y + invite.h + 8.0,
                rgb(message.color()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn blank_and_invited_names_are_refused() {
        let players = vec![PlayerInfo {
            name: "Alex".into(),
            uuid: Uuid::from_u128(1),
            operator: false,
            accepted: true,
            online: false,
        }];
        assert_eq!(check_name("", &players), Some(InviteMessage::NoSuchPlayer));
        assert_eq!(
            check_name("   ", &players),
            Some(InviteMessage::NoSuchPlayer)
        );
        assert_eq!(check_name("alex", &players), Some(InviteMessage::Duplicate));
        assert_eq!(check_name("ALEX", &players), Some(InviteMessage::Duplicate));
        assert_eq!(check_name("Steve", &players), None);
        assert_eq!(InviteMessage::Duplicate.color(), COLOR_RED);
    }

    #[test]
    fn a_name_is_needed_to_invite() {
        let realms = super::super::super::common::session::testing::realms();
        let server = RealmsServer::parse("{}");
        let inbox = Inbox::new();
        let mut screen = RealmsInviteScreen::new(realms.client(), &server, inbox.clone());
        assert!(matches!(screen.invite(), ScreenAction::None));
        assert_eq!(screen.message, Some(InviteMessage::NoSuchPlayer));
        assert!(screen.inviting.is_none());
        assert_eq!(inbox.take(), Vec::<Message>::new());
    }
}
