//! Vanilla `ReportPlayerScreen`: what to report a player for.

use uuid::Uuid;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::social::feed::Feed;
use crate::screens::social::list::PlayerRow;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};
use miraculix::cast::Cast;

use super::form::ReportScreen;
use super::model::Report;

/// `ReportPlayerScreen.SPACING`.
const SPACING: f32 = 6.0;
/// The spacer above Cancel.
const SPACER: f32 = 20.0;

/// Why the chat button is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChatOff {
    DisabledOrBlocked,
    NotReportable,
    NoMessages,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Chat,
    Skin,
    Name,
    Cancel,
}

pub struct ReportPlayerScreen {
    feed: Feed,
    player: PlayerRow,
    widgets: WidgetSet<Id>,
    /// Why the chat button is off, if it is.
    chat_off: Option<ChatOff>,
    title_y: f32,
    message_y: f32,
    width: f32,
    mouse: (f32, f32),
}

impl ReportPlayerScreen {
    #[must_use]
    pub fn new(feed: Feed, player: PlayerRow, chat_disabled_or_blocked: bool) -> Self {
        let button = |key| Button::sized(key, BUTTON_W, BUTTON_H);
        let mut widgets = WidgetSet::new()
            .with_button(Id::Chat, button("gui.abuseReport.type.chat"))
            .with_button(Id::Skin, button("gui.abuseReport.type.skin"))
            .with_button(Id::Name, button("gui.abuseReport.type.name"))
            .with_button(Id::Cancel, button("gui.cancel"));
        let chat_off = if chat_disabled_or_blocked {
            Some(ChatOff::DisabledOrBlocked)
        } else if !player.chat_reportable {
            Some(ChatOff::NotReportable)
        } else if !player.recent_messages {
            Some(ChatOff::NoMessages)
        } else {
            None
        };
        widgets.set_enabled(Id::Chat, chat_off.is_none());
        Self {
            feed,
            player,
            widgets,
            chat_off,
            title_y: 0.0,
            message_y: 0.0,
            width: 0.0,
            mouse: (-1.0, -1.0),
        }
    }

    fn press(&self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        let reported: Uuid = self.player.id;
        let report = match id {
            Id::Chat => Report::chat(reported),
            Id::Skin => {
                let textures = self
                    .feed
                    .borrow()
                    .seen_player(reported)
                    .and_then(|player| player.textures.clone());
                Report::skin(reported, textures.as_deref().and_then(skin_url))
            }
            Id::Name => Report::name(reported, self.player.name.clone()),
            Id::Cancel => return ScreenAction::Back,
        };
        ScreenAction::Replace(Box::new(ReportScreen::new(self.feed.clone(), report)))
    }

    /// The chat button's tooltip text.
    fn chat_tooltip_text(&self, ui: &Ui) -> Option<String> {
        Some(match self.chat_off? {
            ChatOff::DisabledOrBlocked => ui
                .tr("gui.socialInteractions.tooltip.report.chat_disabled_or_blocked")
                .to_owned(),
            ChatOff::NotReportable => ui
                .tr("gui.socialInteractions.tooltip.report.not_reportable")
                .to_owned(),
            ChatOff::NoMessages => ui.lang.format(
                "gui.socialInteractions.tooltip.report.no_messages",
                &[&self.player.name],
            ),
        })
    }
}

/// The skin's address in a `textures` property (`DownloadedTexture.url`), none for a
/// default skin.
#[must_use]
pub(crate) fn skin_url(textures: &str) -> Option<String> {
    let decoded = melon_base::util::base64::decode(textures)?;
    let json: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    json.pointer("/textures/SKIN/url")?
        .as_str()
        .map(str::to_owned)
}

impl Screen for ReportPlayerScreen {
    /// `init`: title, message, the three kinds, a spacer and Cancel, centred.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let message_lines = ctx.lang.get("gui.abuseReport.message").lines().count();
        let message_h = message_lines.nearest_as::<f32>() * LINE_HEIGHT;
        let total = LINE_HEIGHT
            + SPACING
            + SPACING
            + message_h
            + SPACING
            + SPACING
            + (BUTTON_H + SPACING) * 3.0
            + SPACER
            + SPACING
            + BUTTON_H;
        self.title_y = ((height - total) / 2.0).floor();
        self.message_y = self.title_y + LINE_HEIGHT + SPACING * 2.0;
        let mut y = self.message_y + message_h + SPACING * 2.0;
        let x = ((width - BUTTON_W) / 2.0).floor();
        for id in [Id::Chat, Id::Skin, Id::Name] {
            self.widgets.set_position(id, x, y);
            y += BUTTON_H + SPACING;
        }
        self.widgets
            .set_position(Id::Cancel, x, y + SPACER + SPACING);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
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

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = (self.width / 2.0).floor();
        let title = ui.tr("gui.abuseReport.title");
        ui.centered(title, center, self.title_y, [1.0; 4]);
        let message = ui.tr("gui.abuseReport.message");
        for (i, line) in message.lines().enumerate() {
            let y = self.message_y + i.nearest_as::<f32>() * LINE_HEIGHT;
            ui.centered(line, center, y, [1.0; 4]);
        }
        self.widgets.draw(ui);
        let chat = self.widgets.button(Id::Chat);
        let rect = Rect::new(chat.x, chat.y, chat.w, chat.h);
        if rect.contains(self.mouse.0, self.mouse.1)
            && let Some(text) = self.chat_tooltip_text(ui)
        {
            ui.widget_tooltip(&text, self.mouse, rect);
        }
    }
}
