//! Vanilla `OnlineOptionsScreen`: the Friends List settings.
//!
//! Only its Friends List section: Melon has no server listing or Realms
//! notification options for the Servers and Realms sections under it.

use melon_core::cycle::Cycle;
use melon_net::friends::{ActionPoll, Friends, PendingAction};
use melon_services::ResultCode;
use melon_settings::options::{Config, Toggle};
use std::sync::Arc;

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::friends::{FriendsListConfirmScreen, privacy_link_screen};
use crate::screens::options::{on_off_label, value_label};
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui, Widget};

/// `OptionsSubScreen`'s layout.
const LAYOUT: HeaderFooter = HeaderFooter::DEFAULT;
/// `OptionsList`: row height, entry padding, a header's height and text padding.
const ROW_H: f32 = 25.0;
const ENTRY_PAD: f32 = 2.0;
const HEADER_H: f32 = 18.0;
const HEADER_TEXT_PAD: f32 = 4.0;
/// `OptionsList.Entry`'s gap between the columns; `addBig`'s width.
const COLUMN_GAP: f32 = 10.0;
const BIG_W: f32 = BUTTON_W * 2.0 + COLUMN_GAP;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    FriendsList,
    AllowRequests,
    InGameNotification,
    Presence,
    XboxSettings,
    Done,
}

/// The list's options, in vanilla's order.
const OPTIONS: [Id; 5] = [
    Id::FriendsList,
    Id::AllowRequests,
    Id::InGameNotification,
    Id::Presence,
    Id::XboxSettings,
];

/// A friend setting's change on its way.
enum Change {
    /// Allow Requests switched to the value shown until the answer.
    AllowRequests(PendingAction, bool),
    /// The list turned off: the settings before, restored if it fails.
    ListOff {
        action: PendingAction,
        list: bool,
        invites: bool,
    },
}

/// `OnlineOptionsScreen`.
pub(crate) struct OnlineOptionsScreen {
    widgets: WidgetSet<Id>,
    changes: Vec<Change>,
    /// The header's text top.
    header_y: f32,
    mouse: (f32, f32),
}

impl OnlineOptionsScreen {
    pub(crate) fn new() -> Self {
        let button = |w| Button::sized("", w, BUTTON_H);
        Self {
            widgets: WidgetSet::new()
                .with_button(Id::FriendsList, button(BUTTON_W))
                .with_button(Id::AllowRequests, button(BUTTON_W))
                .with_button(Id::InGameNotification, button(BUTTON_W))
                .with_button(Id::Presence, button(BUTTON_W))
                .with_button(Id::XboxSettings, button(BIG_W))
                .with_button(Id::Done, Button::sized("gui.done", WIDE_BUTTON_W, BUTTON_H)),
            changes: Vec::new(),
            header_y: 0.0,
            mouse: (-1.0, -1.0),
        }
    }

    /// `updateFriendListDependentButtons`: what can be used.
    fn update_buttons(&mut self) {
        let friends = melon_net::friends::get();
        let enabled = friends.as_ref().is_some_and(|f| f.friend_list_enabled());
        self.widgets.set_enabled(Id::FriendsList, friends.is_some());
        for id in [Id::AllowRequests, Id::InGameNotification, Id::Presence] {
            self.widgets.set_enabled(id, enabled);
        }
    }

    /// Allow Requests as shown: the value asked for while it is on its way.
    fn allow_shown(&self, friends: &Friends) -> bool {
        self.changes
            .iter()
            .find_map(|change| match change {
                Change::AllowRequests(_, value) => Some(*value),
                Change::ListOff { .. } => None,
            })
            .unwrap_or_else(|| friends.allow_friend_requests())
    }

    fn label(&self, id: Id, ctx: &ScreenContext) -> Option<String> {
        let lang = ctx.lang;
        let friends = melon_net::friends::get();
        Some(match id {
            Id::FriendsList => on_off_label(
                lang,
                "options.friendsList",
                friends.as_ref().is_some_and(|f| f.friend_list_enabled()),
            ),
            Id::AllowRequests => on_off_label(
                lang,
                "options.allowFriendRequests",
                friends.as_ref().is_some_and(|f| self.allow_shown(f)),
            ),
            Id::InGameNotification => on_off_label(
                lang,
                "options.inGameNotification",
                ctx.config.toggles.on(Toggle::InGameNotification),
            ),
            Id::Presence => value_label(
                lang,
                "options.sharePresence",
                lang.get(ctx.config.share_presence.key()),
            ),
            Id::XboxSettings => lang.get("options.online.xboxSettings").to_owned(),
            Id::Done => return None,
        })
    }

    fn tooltip(id: Id, config: &Config) -> Option<&'static str> {
        match id {
            Id::AllowRequests => Some("options.allowFriendRequests.tooltip"),
            Id::InGameNotification => Some("options.inGameNotification.tooltip"),
            Id::Presence => Some(config.share_presence.tooltip()),
            _ => None,
        }
    }

    fn press(&mut self, id: Id) -> ScreenAction {
        let friends = melon_net::friends::get();
        match (id, friends) {
            (Id::Done, _) => ScreenAction::Back,
            (Id::XboxSettings, _) => ScreenAction::open(privacy_link_screen()),
            (Id::InGameNotification, _) => ScreenAction::ChangeConfig(Box::new(|config| {
                config.toggles.flip(Toggle::InGameNotification);
            })),
            (Id::Presence, _) => ScreenAction::ChangeConfig(Box::new(|config| {
                config.share_presence = config.share_presence.next();
            })),
            (Id::FriendsList, Some(friends)) => self.toggle_list(&friends),
            (Id::AllowRequests, Some(friends)) => {
                let allow = !self.allow_shown(&friends);
                let action = friends.apply_friend_settings(friends.friend_list_enabled(), allow);
                self.changes.push(Change::AllowRequests(action, allow));
                ScreenAction::None
            }
            (Id::FriendsList | Id::AllowRequests, None) => ScreenAction::None,
        }
    }

    /// `onFriendsListToggled`.
    fn toggle_list(&mut self, friends: &Arc<Friends>) -> ScreenAction {
        if !friends.friend_list_enabled() {
            return ScreenAction::open(FriendsListConfirmScreen::for_options());
        }
        let (list, invites) = (true, friends.allow_friend_requests());
        friends.set_friend_list_enabled(false);
        friends.set_allow_friend_requests(false);
        let action = friends.apply_friend_settings(false, false);
        self.changes.push(Change::ListOff {
            action,
            list,
            invites,
        });
        self.update_buttons();
        ScreenAction::ChangeConfig(Box::new(|config| {
            config.toggles.set(Toggle::InGameNotification, false);
        }))
    }

    /// The answers that came: a failed turn-off is undone.
    fn finish_changes(&mut self) {
        let friends = melon_net::friends::get();
        self.changes.retain(|change| {
            let (action, undo) = match change {
                Change::AllowRequests(action, _) => (action, None),
                Change::ListOff {
                    action,
                    list,
                    invites,
                } => (action, Some((*list, *invites))),
            };
            let poll = action.poll();
            if poll == ActionPoll::Running {
                return true;
            }
            if let (Some((list, invites)), Some(friends)) = (undo, &friends)
                && poll != ActionPoll::Done(ResultCode::Success)
            {
                friends.set_friend_list_enabled(list);
                friends.set_allow_friend_requests(invites);
            }
            false
        });
    }
}

impl Screen for OnlineOptionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let start = LAYOUT.top() + ENTRY_PAD;
        self.header_y = start + ENTRY_PAD + HEADER_TEXT_PAD;
        let left = (width / 2.0 - BUTTON_W - COLUMN_GAP / 2.0).floor();
        let right = left + BUTTON_W + COLUMN_GAP;
        let row = |r: f32| start + HEADER_H + r * ROW_H + ENTRY_PAD;
        let w = &mut self.widgets;
        w.set_position(Id::FriendsList, left, row(0.0));
        w.set_position(Id::AllowRequests, right, row(0.0));
        w.set_position(Id::InGameNotification, left, row(1.0));
        w.set_position(Id::Presence, right, row(1.0));
        w.set_position(Id::XboxSettings, left, row(2.0));
        w.set_position(
            Id::Done,
            (width / 2.0 - WIDE_BUTTON_W / 2.0).floor(),
            LAYOUT.footer_button_y(height),
        );
        self.update_buttons();
    }

    fn tick(&mut self) {
        self.finish_changes();
        self.update_buttons();
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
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
        self.press(id)
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => {
                ctx.click();
                self.press(id)
            }
            _ => ScreenAction::None,
        }
    }

    fn on_resume(&mut self, _ctx: &ScreenContext) {
        self.update_buttons();
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        ui.menu_background();
        let (top, bottom) = (LAYOUT.top(), LAYOUT.bottom(ui.height));
        ui.list_background(top, bottom);
        ui.clip(Rect::new(0.0, top, ui.width, bottom - top));
        let header = ui.tr("options.online.friends.header");
        ui.section_header(header, self.header_y);
        ui.unclip();
        self.widgets.draw_with(ui, |id| self.label(id, ctx));
        let title = ui.tr("options.online.title");
        ui.title(title, LAYOUT.title_y());
        // Tooltips show over inactive buttons too.
        let (x, y) = self.mouse;
        let hovered = OPTIONS.into_iter().find_map(|id| {
            let rect = self.widgets.button(id).rect();
            rect.contains(x, y)
                .then(|| Self::tooltip(id, ctx.config).map(|key| (key, rect)))
                .flatten()
        });
        if let Some((key, rect)) = hovered {
            let text = ui.tr(key);
            ui.widget_tooltip(text, self.mouse, rect);
        }
    }
}
