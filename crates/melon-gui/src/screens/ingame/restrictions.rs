//! Vanilla `RestrictionsScreen`: what the chat lets this player do, from the
//! chat's restricted prompt and World Options' Restrictions.

use crate::overlay::chat::abilities::ChatAbilities;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::options::chat::chat_options_screen;
use crate::text::font::LINE_HEIGHT;
use crate::text::{Format, StyledText, TextStyle, colors};
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::set::{KeyResult, WidgetSet};
use melon_assets::i18n::Lang;
use miraculix::cast::Cast;

const LAYOUT: HeaderFooter = HeaderFooter::DEFAULT;
/// `textBoxWidth`: the texts' `FocusableTextWidget.maxWidth`.
const TEXT_W: f32 = 250.0;
/// `FocusableTextWidget.DEFAULT_PADDING`.
const TEXT_PADDING: f32 = 4.0;
/// The restriction's action button.
const ACTION_W: f32 = 200.0;
/// The `SpacerElement(10, 10)` after the restrictions.
const SPACER: f32 = 10.0;
/// The footer's `spacing(8)`.
const FOOTER_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    /// The restriction's `GO_TO_CHAT_SETTINGS`.
    ChatSettings,
    XboxSettings,
    Done,
}

/// `RestrictionsScreen`.
pub struct RestrictionsScreen {
    abilities: ChatAbilities,
    widgets: WidgetSet<Id>,
    /// The restriction's lines, then the permissions', wrapped at layout.
    restriction: Vec<StyledText>,
    permissions: Vec<StyledText>,
    /// The top of the restriction's text and of the permissions' text.
    restriction_y: f32,
    permissions_y: f32,
}

impl RestrictionsScreen {
    #[must_use]
    pub fn new(abilities: ChatAbilities) -> Self {
        // Tab goes through the body before the footer, as the layout adds them.
        let mut widgets = WidgetSet::new();
        if let Some(restriction) = abilities.restrictions().next() {
            widgets = widgets.with_button(
                Id::ChatSettings,
                Button::sized(restriction.action_key(), ACTION_W, BUTTON_H),
            );
        }
        let widgets = widgets
            .with_button(
                Id::XboxSettings,
                Button::sized("options.online.xboxSettings", BUTTON_W, BUTTON_H),
            )
            .with_button(Id::Done, Button::sized("gui.done", BUTTON_W, BUTTON_H));
        Self {
            abilities,
            widgets,
            restriction: Vec::new(),
            permissions: Vec::new(),
            restriction_y: 0.0,
            permissions_y: 0.0,
        }
    }

    /// `createPermissionStatus` for each chat permission, and
    /// `createPlayerChatPermissionStatus` with `allowChatOnlyWithFriend`.
    fn permission_lines(abilities: ChatAbilities, lang: &Lang) -> Vec<(String, [f32; 3])> {
        let status = |id: &str, allowed: bool| {
            let (state, color) = if allowed {
                ("allowed", colors::GREEN)
            } else {
                ("denied", colors::RED)
            };
            (
                lang.get_dynamic(&format!("restrictions_screen.permission.{id}.{state}"))
                    .to_owned(),
                color,
            )
        };
        let player_messages = if !abilities.can_receive_player_messages() {
            status("receive_player_messages", false)
        } else if abilities.friends_only() {
            (
                lang.get("restrictions_screen.permission.receive_player_messages.friends_only")
                    .to_owned(),
                colors::YELLOW,
            )
        } else {
            status("receive_player_messages", true)
        };
        vec![
            status("send_messages", abilities.can_send_messages()),
            status("send_commands", abilities.can_send_commands()),
            status(
                "receive_system_messages",
                abilities.can_receive_system_messages(),
            ),
            player_messages,
        ]
    }

    /// A `FocusableTextWidget`'s height: its lines inside the padding.
    fn text_height(lines: &[StyledText]) -> f32 {
        lines.len().nearest_as::<f32>() * LINE_HEIGHT + TEXT_PADDING * 2.0
    }

    fn draw_text(ui: &mut Ui, lines: &[StyledText], top: f32) {
        let center = (ui.width / 2.0).trunc();
        for (i, line) in lines.iter().enumerate() {
            let width = ui.styled_width(line);
            let y = top + TEXT_PADDING + i.nearest_as::<f32>() * LINE_HEIGHT;
            ui.styled(line, center - (width / 2.0).trunc(), y, [1.0; 3]);
        }
    }

    fn pressed(id: Id, ctx: &ScreenContext) -> ScreenAction {
        match id {
            Id::ChatSettings => ScreenAction::open(chat_options_screen(ctx)),
            Id::XboxSettings => ScreenAction::open(crate::screens::friends::privacy_link_screen()),
            Id::Done => ScreenAction::Back,
        }
    }
}

impl Screen for RestrictionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let font = &ctx.assets.font;
        let lang = ctx.lang;
        let wrap_w = TEXT_W - TEXT_PADDING * 2.0;
        self.restriction =
            self.abilities
                .restrictions()
                .next()
                .map_or_else(Vec::new, |restriction| {
                    let mut style = TextStyle::colored(colors::RED);
                    style.formats.set(Format::Bold, true);
                    let mut text = StyledText::default();
                    text.push(lang.get(restriction.display_key()), &style);
                    crate::text::wrap(font, &text, wrap_w)
                });
        self.permissions = Self::permission_lines(self.abilities, lang)
            .into_iter()
            .flat_map(|(line, color)| {
                crate::text::wrap(font, &StyledText::colored(&line, color), wrap_w)
            })
            .collect();

        // The body's column, centred in the contents as `ScrollableLayout` is.
        let restricted = !self.restriction.is_empty();
        let restriction_h = if restricted {
            Self::text_height(&self.restriction) + BUTTON_H + SPACER
        } else {
            0.0
        };
        let body_h = restriction_h + Self::text_height(&self.permissions);
        let area_h = LAYOUT.bottom(height) - LAYOUT.top();
        let top = LAYOUT.top() + ((area_h - body_h) / 2.0).trunc().max(0.0);
        self.restriction_y = top;
        if restricted {
            let button_y = top + Self::text_height(&self.restriction);
            self.widgets.set_position(
                Id::ChatSettings,
                ((width - ACTION_W) / 2.0).trunc(),
                button_y,
            );
        }
        self.permissions_y = top + restriction_h;
        self.widgets.centered_row(
            &[Id::XboxSettings, Id::Done],
            width,
            LAYOUT.footer_button_y(height),
            FOOTER_GAP,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let Some(id) = self.widgets.click(x, y) else {
            return ScreenAction::None;
        };
        ctx.click();
        Self::pressed(id, ctx)
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let KeyResult::Pressed(id) = self.widgets.key(&event) {
            ctx.click();
            return Self::pressed(id, ctx);
        }
        ScreenAction::None
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        ui.title(ui.tr("restrictions_screen.title"), LAYOUT.title_y());
        Self::draw_text(ui, &self.restriction, self.restriction_y);
        Self::draw_text(ui, &self.permissions, self.permissions_y);
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::Widget;
    use melon_settings::options::ChatVisibility;

    #[test]
    fn friends_only_chat_is_yellow_and_the_options_restriction_has_its_button() {
        let lang = Lang::empty();
        let friends = ChatAbilities::new(ChatVisibility::Full, true);
        let lines = RestrictionsScreen::permission_lines(friends, &lang);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[3].1, colors::YELLOW);
        assert!(lines[..3].iter().all(|(_, color)| *color == colors::GREEN));
        let mut screen = RestrictionsScreen::new(friends);
        screen.widgets.tab(false);
        assert_eq!(
            screen.widgets.focused(),
            Some(Id::XboxSettings),
            "no action button"
        );

        let hidden = ChatAbilities::new(ChatVisibility::Hidden, true);
        let lines = RestrictionsScreen::permission_lines(hidden, &lang);
        assert!(lines.iter().all(|(_, color)| *color == colors::RED));
        let mut screen = RestrictionsScreen::new(hidden);
        assert_eq!(screen.widgets.button(Id::ChatSettings).rect().w, ACTION_W);
        screen.widgets.tab(false);
        assert_eq!(screen.widgets.focused(), Some(Id::ChatSettings));
    }
}
