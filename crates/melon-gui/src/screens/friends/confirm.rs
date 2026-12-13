//! `FriendsListConfirmScreen`: turning the Friends List on.

use melon_net::friends::{ActionPoll, PendingAction};
use melon_services::ResultCode;
use miraculix::cast::Cast;

use super::{linked_text, privacy_link_screen, styled_key};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, Format, StyledText, colors};
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `Button.DEFAULT_WIDTH`.
const BUTTON_W: f32 = 150.0;
/// `FocusableTextWidget.DEFAULT_PADDING`.
const TEXT_PADDING: f32 = 4.0;

/// What turning the list on is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    /// `confirmFriendsListEnabled`: the overlay opens once it is on.
    Overlay { has_background: bool },
    /// Online Options' Friends List button: back to the options at once.
    Options,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    TurnOn,
    TurnOff,
}

/// `FriendsListConfirmScreen`.
pub struct FriendsListConfirmScreen {
    purpose: Purpose,
    widgets: WidgetSet<Choice>,
    /// `applyFriendSettings(true, true)` on its way.
    pending: Option<PendingAction>,
    title: StyledText,
    title_at: (f32, f32),
    /// The message's lines and their centre.
    lines: Vec<StyledText>,
    message_at: (f32, f32),
    /// The layout's bounds, for the background.
    layout: Rect,
    mouse: (f32, f32),
}

impl FriendsListConfirmScreen {
    fn new(purpose: Purpose) -> Self {
        let button = |key| Button::sized(key, BUTTON_W, BUTTON_H);
        Self {
            purpose,
            widgets: WidgetSet::new()
                .with_button(Choice::TurnOn, button("options.friendsList.confirm.turnOn"))
                .with_button(
                    Choice::TurnOff,
                    button("options.friendsList.confirm.turnOff"),
                ),
            pending: None,
            title: StyledText::default(),
            title_at: (0.0, 0.0),
            lines: Vec::new(),
            message_at: (0.0, 0.0),
            layout: Rect::default(),
            mouse: (-1.0, -1.0),
        }
    }

    /// Before the overlay (`confirmFriendsListEnabled`).
    #[must_use]
    pub fn before_overlay(has_background: bool) -> Self {
        Self::new(Purpose::Overlay { has_background })
    }

    /// From Online Options' Friends List button.
    #[must_use]
    pub(crate) fn for_options() -> Self {
        Self::new(Purpose::Options)
    }

    /// The callback with `accepted`.
    fn choose(&mut self, choice: Choice) -> ScreenAction {
        let Some(friends) = melon_net::friends::get() else {
            return ScreenAction::Back;
        };
        match (choice, self.purpose) {
            (Choice::TurnOff, _) => ScreenAction::Back,
            (Choice::TurnOn, Purpose::Overlay { .. }) => {
                self.pending = Some(friends.apply_friend_settings(true, true));
                ScreenAction::None
            }
            (Choice::TurnOn, Purpose::Options) => {
                friends.set_friend_list_enabled(true);
                friends.set_allow_friend_requests(true);
                // Its result changes nothing the options don't show already.
                drop(friends.apply_friend_settings(true, true));
                ScreenAction::Back
            }
        }
    }

    /// A link of the message under `(x, y)`.
    fn link_at(&self, ctx: &ScreenContext, x: f32, y: f32) -> bool {
        let (center, top) = self.message_at;
        let row = ((y - top) / 9.0).floor();
        if row < 0.0 {
            return false;
        }
        let Some(line) = self.lines.get(row.saturating_as::<usize>()) else {
            return false;
        };
        let font = &ctx.assets.font;
        let left = center - (text::width(font, line) / 2.0).trunc();
        text::style_at(font, line, x - left).is_some_and(|style| style.click.is_some())
    }
}

impl Screen for FriendsListConfirmScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let font = &ctx.assets.font;
        self.title = styled_key(
            ctx.lang,
            "options.friendsList.confirm.title",
            None,
            &[Format::Underlined],
        );
        let message = linked_text(
            ctx.lang,
            "options.friendsList.confirm.message",
            "options.friendsList.confirm.message.link",
            None,
            colors::BLUE,
        );
        // `maxWidth(width - 180)`, the padding inside, at most 15 rows.
        let text_w = width - 180.0;
        self.lines = text::wrap(font, &message, text_w - TEXT_PADDING * 2.0);
        self.lines.truncate(15);
        let message_h = self.lines.len().nearest_as::<f32>() * 9.0 + TEXT_PADDING * 2.0;
        let title_w = text::width(font, &self.title);
        let buttons_w = BUTTON_W * 2.0 + 4.0;
        // Title, message (padded 10/5), buttons (16 above), 8 apart.
        let layout_w = title_w.max(text_w + 20.0).max(buttons_w);
        let block_h = 5.0 + message_h + 5.0;
        let layout_h = 9.0 + 8.0 + block_h + 8.0 + 16.0 + BUTTON_H;
        let x = ((width - layout_w) / 2.0).trunc();
        let y = ((height - layout_h) / 2.0).trunc();
        self.layout = Rect::new(x, y, layout_w, layout_h);
        self.title_at = (x + ((layout_w - title_w) / 2.0).trunc(), y);
        let text_x = x + ((layout_w - (text_w + 20.0)) / 2.0).trunc() + 10.0;
        self.message_at = (
            text_x + (text_w / 2.0).trunc(),
            y + 9.0 + 8.0 + 5.0 + TEXT_PADDING,
        );
        let buttons_y = y + 9.0 + 8.0 + block_h + 8.0 + 16.0;
        let buttons_x = x + ((layout_w - buttons_w) / 2.0).trunc();
        self.widgets.row(
            &[Choice::TurnOn, Choice::TurnOff],
            buttons_x,
            buttons_y,
            4.0,
        );
    }

    fn poll(&mut self) -> ScreenAction {
        let Some(pending) = &self.pending else {
            return ScreenAction::None;
        };
        match pending.poll() {
            ActionPoll::Running => ScreenAction::None,
            ActionPoll::Done(ResultCode::Success) => {
                self.pending = None;
                match self.purpose {
                    Purpose::Overlay { has_background } => ScreenAction::Replace(Box::new(
                        super::FriendsOverlayScreen::new(has_background),
                    )),
                    Purpose::Options => ScreenAction::None,
                }
            }
            ActionPoll::Done(_) | ActionPoll::Failed => {
                self.pending = None;
                ScreenAction::None
            }
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(choice) = self.widgets.click(x, y) {
            ctx.click();
            return self.choose(choice);
        }
        if self.link_at(ctx, x, y) {
            return ScreenAction::open(privacy_link_screen());
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(choice) => {
                ctx.click();
                self.choose(choice)
            }
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let layout = self.layout;
        ui.sprite(
            ui.assets.friends.background_dark,
            Rect::new(
                layout.x - 18.0,
                layout.y - 18.0,
                layout.w + 37.0,
                layout.h + 37.0,
            ),
        );
        let (title_x, title_y) = self.title_at;
        ui.styled(&self.title, title_x, title_y, [1.0; 3]);
        let (center, top) = self.message_at;
        for (i, line) in self.lines.iter().enumerate() {
            let width = ui.styled_width(line);
            let y = top + i.nearest_as::<f32>() * 9.0;
            ui.styled(line, center - (width / 2.0).trunc(), y, [1.0; 3]);
        }
        self.widgets.draw(ui);
    }
}
