//! `FriendsOverlayScreen` (26.4): the friends list and the pending requests in a
//! panel under a title, over the screen it was opened from. The Friends tab has the
//! own profile and visibility on top, and one box both to search the list and to
//! send a request; a friend's row opens their Player Options.

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use melon_assets::i18n::Lang;
use melon_core::bits::Bits;
use melon_core::cycle::Cycle;
use melon_core::math::argb;
use melon_net::friends::{ActionPoll, Friends, ListState, Notice, PendingAction};
use melon_services::{FriendDto, PresenceStatus};
use melon_settings::input::InputBind;
use melon_settings::options::PresenceSharing;
use miraculix::cast::Cast;
use uuid::Uuid;

use super::content::{
    Content, Item, Placed, Tab, Texts, View, friends_tab, loading_dots, pending_tab,
};
use super::panel::{
    BUTTON, EntryRects, EntryState, IconButton, LIST_MARGIN, LIST_W, Look, OVERLAY_W, PROFILE_H,
    PanelLayout, PlayerStatus, ProfileRects, SEPARATOR_H, SortBy, draw_entry, draw_icon_button,
    draw_light_background, draw_profile, draw_separator, draw_tab,
};
use super::scroll::ScrollArea;
use super::{privacy_link_screen, system_toast};
use crate::screen::{CursorKind, FriendsRole, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, StyledText, TextStyle};
use crate::widgets::edit_box::EditBox;
use crate::widgets::{Rect, Ui, Widget};

/// `TAB_BUTTON_WIDTH`.
const TAB_W: f32 = 110.0;
const TAB_WIDTHS: [f32; 2] = [TAB_W, TAB_W];
/// `FriendsTab`'s header: padding, spacing.
const HEADER_PADDING: f32 = 4.0;
const HEADER_SPACING: f32 = 3.0;
/// `FriendsTab`'s header height: the profile, the separator, the input row.
const FRIENDS_HEADER_H: f32 = HEADER_PADDING
    + PROFILE_H
    + HEADER_SPACING
    + SEPARATOR_H
    + HEADER_SPACING
    + BUTTON
    + HEADER_PADDING;
/// `AddFriendWidget.INPUT_SPACING` and its edit box (`width - 48`).
const INPUT_SPACING: f32 = 4.0;
const EDIT_W: f32 = LIST_W - 48.0;
/// `PendingTab`'s search bar: `padding(6, 5)`, then the separator.
const SEARCH_PAD_Y: f32 = 5.0;
const PENDING_HEADER_H: f32 = SEARCH_PAD_Y + BUTTON + SEARCH_PAD_Y + SEPARATOR_H;
/// `EditBox`'s default `maxLength`.
const NAME_MAX: usize = 32;
/// `LoadingDotsWidget`'s dots (`-8355712`).
const DOTS_COLOR: [f32; 4] = argb(0xFF80_8080);
/// `EditBox.DEFAULT_TEXT_COLOR_UNEDITABLE`.
const UNEDITABLE: [f32; 4] = argb(0xFF70_7070);

/// `AddFriendWidget.State`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AddState {
    EmptyInput,
    Ready,
    Sending,
    Disabled,
}

/// A row's parts that can be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum EntryButton {
    /// `FriendEntry.profileButton`: the Player Options.
    Profile,
    /// `IncomingEntry`'s accept and reject.
    Accept,
    Decline,
    /// `OutgoingEntry`'s revoke.
    Revoke,
}

impl EntryButton {
    /// The tooltip while it can be pressed.
    fn tooltip(self) -> &'static str {
        match self {
            Self::Profile => "gui.friends.player_options",
            Self::Accept => "gui.friends.accept.tooltip",
            Self::Decline => "gui.friends.decline.tooltip",
            Self::Revoke => "gui.friends.cancel_request",
        }
    }
}

/// What the mouse is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Tab(Tab),
    /// `AddFriendWidget`'s parts.
    Sort,
    Edit,
    Add,
    /// The profile's name (copied on click) and the visibility button.
    ProfileName,
    Presence,
    /// `PendingTab`'s search bar.
    PendingSearch,
    Entry(Uuid, EntryButton),
    /// A friend's row elsewhere than its button.
    Row(Uuid),
    /// A text's link.
    Link {
        footer: bool,
    },
}

melon_core::bits! {
    /// The overlay's on/off state.
    enum Flag {
        /// A screen is drawn under it (`backgroundScreen != null`).
        Background,
        /// `startFriendAction`: every request's buttons are off until the lists come again.
        EntriesDisabled,
        /// The edit box takes text (`setEditable`).
        Editable,
        /// The add button can be pressed.
        AddActive,
        /// The add button shows the loading dots.
        AddLoading,
    }
}

pub struct FriendsOverlayScreen {
    flags: Bits<Flag>,
    layout: PanelLayout,
    tab: Tab,
    view: View,
    texts: Texts,
    friends_content: Content,
    pending_content: Content,
    friends_scroll: ScrollArea,
    pending_scroll: ScrollArea,
    /// `AddFriendWidget.editBox`: the name to ask, and the list's filter.
    edit: EditBox,
    /// `PendingTab`'s search box, there from [`super::content::SEARCH_THRESHOLD`] requests.
    pending_search: EditBox,
    /// `FriendsListOrder`.
    sort: SortBy,
    /// The friend request being sent by name.
    sending: Option<PendingAction>,
    /// `pendingTabButton`'s count: incoming requests when the lists last came.
    requests_count: usize,
    /// Buttons pressed (`switchToLoadingAfterPress`), shown loading until the next refresh.
    loading: HashSet<(Uuid, EntryButton)>,
    /// The actions started here: a failed one shows the generic toast.
    running: Vec<PendingAction>,
    /// The friend whose profile button has the focus (clicked on their row).
    focused: Option<Uuid>,
    seen_updates: u64,
    seen_presence: u64,
    /// `minecraft.getUser()`: whose profile the tab shows.
    own: (Uuid, String),
    /// `getPublicPresenceStatus`, as the last tick saw it.
    own_status: PresenceStatus,
    mouse: (f32, f32),
}

impl FriendsOverlayScreen {
    /// `new FriendsOverlayScreen(minecraft, backgroundScreen)`.
    #[must_use]
    pub fn new(has_background: bool) -> Self {
        let friends = melon_net::friends::get();
        let mut edit = EditBox::new("gui.friends.enter_nickname", EDIT_W, BUTTON);
        edit.set_max_length(NAME_MAX);
        let pending_search = EditBox::new_search("gui.friends.pending.search", LIST_W, BUTTON);
        let mut screen = Self {
            flags: Bits::NONE.with(Flag::Background, has_background),
            layout: PanelLayout::default(),
            tab: Tab::Friends,
            view: View::Loading,
            texts: Texts::default(),
            friends_content: Content::default(),
            pending_content: Content::default(),
            friends_scroll: ScrollArea::default(),
            pending_scroll: ScrollArea::default(),
            edit,
            pending_search,
            sort: SortBy::default(),
            sending: None,
            requests_count: 0,
            loading: HashSet::new(),
            running: Vec::new(),
            focused: None,
            seen_updates: friends.as_ref().map_or(0, |f| f.updates()),
            seen_presence: friends.as_ref().map_or(0, |f| f.presence_updates()),
            own: friends.as_ref().map_or_default(|f| {
                let profile = f.profile();
                (profile.id, profile.name.clone())
            }),
            own_status: friends
                .as_ref()
                .map_or(PresenceStatus::Offline, |f| f.public_presence()),
            mouse: (-1.0, -1.0),
        };
        screen.apply_state(AddState::EmptyInput, None);
        screen.refresh();
        screen
    }

    fn friends() -> Option<std::sync::Arc<Friends>> {
        melon_net::friends::get()
    }

    /// `AddFriendWidget.applyState`.
    fn apply_state(&mut self, state: AddState, list: Option<ListState>) {
        let (editable, active, loading) = match state {
            AddState::EmptyInput => (true, false, false),
            AddState::Ready => (true, list == Some(ListState::Success), false),
            AddState::Sending => (false, false, true),
            AddState::Disabled => (false, false, false),
        };
        self.flags.set(Flag::Editable, editable);
        self.flags.set(Flag::AddActive, active);
        self.flags.set(Flag::AddLoading, loading);
        if !editable {
            self.edit.set_focused(false);
        }
        self.edit.set_text_color((!editable).then_some(UNEDITABLE));
    }

    /// `AddFriendWidget.getValue`: the box's text, trimmed (the filter too).
    fn value(&self) -> String {
        self.edit.value().trim().to_owned()
    }

    /// `PendingTab`'s filter: its search box's text, trimmed.
    fn pending_filter(&self) -> String {
        if self.view.pending_searchable() {
            self.pending_search.value().trim().to_owned()
        } else {
            String::new()
        }
    }

    /// `EMPTY_INPUT` or `READY`, as the box holds text or not.
    fn input_state(&self) -> AddState {
        if self.value().is_empty() {
            AddState::EmptyInput
        } else {
            AddState::Ready
        }
    }

    /// `refreshLists`.
    fn refresh(&mut self) {
        let Some(friends) = Self::friends() else {
            return;
        };
        let state = friends.list_state();
        let searchable = self.view.pending_searchable();
        self.view = {
            let social = melon_net::social::manager();
            View::of(
                state,
                [
                    friends.friends(),
                    friends.incoming_requests(),
                    friends.outgoing_requests(),
                ],
                &friends.latest_presence(),
                friends.allow_friend_requests(),
                |id| social.visibility(id),
            )
        };
        if searchable && !self.view.pending_searchable() {
            // `hideSearchBar`: the filter goes with it.
            self.pending_search.set_value("");
            self.pending_search.set_focused(false);
        }
        // New entries: their buttons on again.
        self.flags.set(Flag::EntriesDisabled, false);
        self.loading.clear();
        match state {
            ListState::Loading => self.apply_state(AddState::Sending, Some(state)),
            ListState::Success => {
                if let Some(count) = self.view.incoming_count() {
                    self.requests_count = count;
                }
                self.apply_state(self.input_state(), Some(state));
            }
            _ => self.apply_state(AddState::Disabled, Some(state)),
        }
        if self.sending.is_some() {
            self.apply_state(AddState::Sending, Some(state));
        }
        self.rebuild();
    }

    /// The tabs' lists laid out again.
    fn rebuild(&mut self) {
        let content = self.layout.content();
        let friends_list = Rect::new(
            content.x,
            content.y + FRIENDS_HEADER_H,
            OVERLAY_W,
            content.h - FRIENDS_HEADER_H,
        );
        let pending_header = if self.view.pending_searchable() {
            PENDING_HEADER_H
        } else {
            0.0
        };
        let pending_list = Rect::new(
            content.x,
            content.y + pending_header,
            OVERLAY_W,
            content.h - pending_header,
        );
        self.friends_content = friends_tab(
            &self.view,
            &self.texts,
            friends_list.h,
            (&self.value(), self.sort),
        );
        self.pending_content = pending_tab(
            &self.view,
            &self.texts,
            pending_list.h,
            &self.pending_filter(),
        );
        self.friends_scroll
            .set(friends_list, self.friends_content.height);
        self.pending_scroll
            .set(pending_list, self.pending_content.height);
        if self.focused.is_some_and(|id| !self.shows_friend(id)) {
            self.focused = None;
        }
    }

    /// Whether `id`'s row is in the Friends tab.
    fn shows_friend(&self, id: Uuid) -> bool {
        let View::Lists { friends, .. } = &self.view else {
            return false;
        };
        self.friends_content
            .items
            .iter()
            .any(|placed| matches!(placed.item, Item::Friend(i) if friends[i].dto.profile_id == id))
    }

    fn scroll(&self) -> &ScrollArea {
        match self.tab {
            Tab::Friends => &self.friends_scroll,
            Tab::Pending => &self.pending_scroll,
        }
    }

    fn scroll_mut(&mut self) -> &mut ScrollArea {
        match self.tab {
            Tab::Friends => &mut self.friends_scroll,
            Tab::Pending => &mut self.pending_scroll,
        }
    }

    fn content(&self) -> &Content {
        match self.tab {
            Tab::Friends => &self.friends_content,
            Tab::Pending => &self.pending_content,
        }
    }

    /// Where an element of the current tab is on the screen.
    fn placed_rect(&self, placed: &Placed) -> Rect {
        let area = self.scroll().area();
        Rect::new(
            area.x + LIST_MARGIN + placed.x,
            area.y - self.scroll().offset() + placed.y,
            placed.w,
            placed.h,
        )
    }

    fn tab_rect(&self, tab: Tab) -> Rect {
        let index = match tab {
            Tab::Friends => 0,
            Tab::Pending => 1,
        };
        self.layout.tab(&TAB_WIDTHS, index)
    }

    /// `FriendsTab.profileArea`'s top left.
    fn profile_origin(&self) -> (f32, f32) {
        (
            self.layout.x + LIST_MARGIN,
            self.layout.content_y + HEADER_PADDING,
        )
    }

    fn profile_rects(&self, ui_font: &crate::text::font::Font) -> ProfileRects {
        let (x, y) = self.profile_origin();
        ProfileRects::of(x, y, ui_font.text_width(&self.own.1))
    }

    /// The visibility button, right in the profile area.
    fn presence_rect(&self) -> Rect {
        let (x, y) = self.profile_origin();
        Rect::new(
            x + LIST_W - BUTTON,
            y + ((PROFILE_H - BUTTON) / 2.0).trunc(),
            BUTTON,
            BUTTON,
        )
    }

    /// `AddFriendWidget`'s top.
    fn input_y(&self) -> f32 {
        self.layout.content_y
            + HEADER_PADDING
            + PROFILE_H
            + HEADER_SPACING
            + SEPARATOR_H
            + HEADER_SPACING
    }

    fn sort_rect(&self) -> Rect {
        Rect::new(self.layout.x + LIST_MARGIN, self.input_y(), BUTTON, BUTTON)
    }

    fn add_rect(&self) -> Rect {
        let x = self.layout.x + LIST_MARGIN + BUTTON + INPUT_SPACING + EDIT_W + INPUT_SPACING;
        Rect::new(x, self.input_y(), BUTTON, BUTTON)
    }

    /// A row's parts that can be pressed, and where they are.
    fn entry_buttons(&self, item: &Item, rect: Rect) -> Vec<(Uuid, EntryButton, Rect)> {
        let View::Lists {
            friends,
            incoming,
            outgoing,
            ..
        } = &self.view
        else {
            return Vec::new();
        };
        match *item {
            Item::Friend(i) => vec![(
                friends[i].dto.profile_id,
                EntryButton::Profile,
                EntryRects::of(rect, true).profile,
            )],
            Item::Incoming(i) => {
                let id = incoming[i].profile_id;
                vec![
                    (id, EntryButton::Decline, EntryRects::button(rect, 0)),
                    (id, EntryButton::Accept, EntryRects::button(rect, 1)),
                ]
            }
            Item::Outgoing(i) => vec![(
                outgoing[i].profile_id,
                EntryButton::Revoke,
                EntryRects::button(rect, 0),
            )],
            _ => Vec::new(),
        }
    }

    /// Whether a row's button shows loading.
    fn button_loading(&self, id: Uuid, button: EntryButton) -> bool {
        self.loading.contains(&(id, button))
    }

    /// `SpriteIconButton.isActive`: `FriendEntry.disable` leaves the profile on.
    fn button_active(&self, id: Uuid, button: EntryButton) -> bool {
        button == EntryButton::Profile
            || (!self.flags.on(Flag::EntriesDisabled) && !self.button_loading(id, button))
    }

    /// What is under `(x, y)`.
    fn target_at(&self, x: f32, y: f32, font: Option<&crate::text::font::Font>) -> Option<Target> {
        for tab in [Tab::Friends, Tab::Pending] {
            if self.tab_rect(tab).contains(x, y) {
                return Some(Target::Tab(tab));
            }
        }
        match self.tab {
            Tab::Friends => {
                if let Some(font) = font
                    && self.profile_rects(font).name.contains(x, y)
                {
                    return Some(Target::ProfileName);
                }
                let header = [
                    (self.presence_rect(), Target::Presence),
                    (self.sort_rect(), Target::Sort),
                    (self.add_rect(), Target::Add),
                ];
                if let Some((_, target)) = header.iter().find(|(rect, _)| rect.contains(x, y)) {
                    return Some(*target);
                }
                if self.edit.contains(x, y) {
                    return Some(Target::Edit);
                }
            }
            Tab::Pending => {
                if self.view.pending_searchable() && self.pending_search.contains(x, y) {
                    return Some(Target::PendingSearch);
                }
            }
        }
        let area = self.scroll().area();
        if !area.contains(x, y) {
            return None;
        }
        let View::Lists { friends, .. } = &self.view else {
            return self.text_target(x, y, font);
        };
        for placed in &self.content().items {
            let rect = self.placed_rect(placed);
            if !rect.contains(x, y) {
                continue;
            }
            if let Item::Text { lines, footer } = &placed.item {
                return link_at(font?, lines, rect, x, y)
                    .then_some(Target::Link { footer: *footer });
            }
            let button = self
                .entry_buttons(&placed.item, rect)
                .into_iter()
                .find(|(_, _, button)| button.contains(x, y))
                .map(|(id, button, _)| Target::Entry(id, button));
            if button.is_some() {
                return button;
            }
            if let Item::Friend(i) = placed.item {
                return Some(Target::Row(friends[i].dto.profile_id));
            }
            return None;
        }
        None
    }

    /// A link of a text in a list that has no rows.
    fn text_target(
        &self,
        x: f32,
        y: f32,
        font: Option<&crate::text::font::Font>,
    ) -> Option<Target> {
        let font = font?;
        self.content().items.iter().find_map(|placed| {
            let rect = self.placed_rect(placed);
            match &placed.item {
                Item::Text { lines, footer } if rect.contains(x, y) => {
                    link_at(font, lines, rect, x, y).then_some(Target::Link { footer: *footer })
                }
                _ => None,
            }
        })
    }

    /// `TabManager.setCurrentTab(tab, true)`.
    fn select_tab(&mut self, tab: Tab, ctx: &ScreenContext) {
        if self.tab != tab {
            ctx.click();
            self.tab = tab;
            self.edit.set_focused(false);
            self.pending_search.set_focused(false);
        }
    }

    /// The add button's `onPress`.
    fn press_add(&mut self, ctx: &ScreenContext) {
        let Some(friends) = Self::friends() else {
            return;
        };
        let name = self.value();
        if name.is_empty() {
            self.apply_state(AddState::EmptyInput, None);
            return;
        }
        if let Some(reason) = invalid_input_reason(&friends, &name, ctx.lang) {
            system_toast(&reason);
            self.apply_state(AddState::Ready, Some(friends.list_state()));
            return;
        }
        self.apply_state(AddState::Sending, None);
        self.sending = Some(friends.send_friend_request(name));
    }

    /// A row's button pressed.
    fn press_entry(&mut self, id: Uuid, button: EntryButton) -> ScreenAction {
        let Some(friends) = Self::friends() else {
            return ScreenAction::None;
        };
        let action = match button {
            EntryButton::Profile => return self.open_player_options(id),
            EntryButton::Accept => friends.accept_incoming_friend_request(id),
            EntryButton::Decline => friends.decline_incoming_friend_request(id),
            EntryButton::Revoke => friends.revoke_outgoing_friend_request(id),
        };
        // `startFriendAction`, the pressed button loading.
        self.loading.insert((id, button));
        self.flags.set(Flag::EntriesDisabled, true);
        self.running.push(action);
        ScreenAction::None
    }

    /// `openPlayerOptions`: the friend's Player Options over this overlay.
    fn open_player_options(&self, id: Uuid) -> ScreenAction {
        let View::Lists { friends, .. } = &self.view else {
            return ScreenAction::None;
        };
        let Some(row) = friends.iter().find(|row| row.dto.profile_id == id) else {
            return ScreenAction::None;
        };
        crate::screens::social::options::friend_options(id, &row.dto.name)
    }

    /// The actions that finished: `exceptionally(onActionFailed)`; and the request
    /// sent by name (`thenAcceptAsync`: the box emptied, the lists again).
    fn finish_actions(&mut self, friends: &Friends) -> bool {
        let mut failed = false;
        self.running.retain(|action| match action.poll() {
            ActionPoll::Running => true,
            done => {
                failed |= done == ActionPoll::Failed;
                false
            }
        });
        if failed {
            melon_base::warn!("Friend action failed");
            friends.notify(Notice::Failure("gui.friends.toast.generic_error"));
        }
        if let Some(sending) = &self.sending
            && sending.poll() != ActionPoll::Running
        {
            self.sending = None;
            self.edit.set_value("");
            self.apply_state(AddState::EmptyInput, None);
            return true;
        }
        failed
    }

    /// The tab button's label.
    fn tab_label(&self, tab: Tab, lang: &Lang) -> String {
        match tab {
            Tab::Friends => lang.get("gui.friends.tab_friends").to_owned(),
            Tab::Pending => lang.format(
                "gui.friends.requests_count",
                &[&self.requests_count.to_string()],
            ),
        }
    }

    /// `FriendsTab`'s header: the profile and visibility on the light background,
    /// the separator, `AddFriendWidget`.
    fn draw_friends_header(&self, ui: &mut Ui, sharing: PresenceSharing, hovered: Option<Target>) {
        let (x, y) = (self.layout.x, self.layout.content_y);
        let (profile_x, profile_y) = self.profile_origin();
        // `extractBackground`: the profile area and its margins.
        draw_light_background(
            ui,
            Rect::new(
                profile_x - LIST_MARGIN,
                profile_y - HEADER_PADDING,
                LIST_W + 2.0 * LIST_MARGIN,
                PROFILE_H + HEADER_PADDING + HEADER_SPACING,
            ),
        );
        let rects = self.profile_rects(ui.font());
        draw_profile(
            ui,
            &rects,
            (self.own.0, &self.own.1),
            PlayerStatus {
                presence: Some(self.own_status),
                visibility: melon_net::social::Visibility::Normal,
            },
            hovered == Some(Target::ProfileName),
        );
        let presence = self.presence_rect();
        draw_icon_button(
            ui,
            presence,
            IconButton {
                look: Look::of(true, hovered == Some(Target::Presence), false),
                icon: ui.assets.friends.presence[presence_index(sharing)],
                size: (16.0, 16.0),
            },
        );
        draw_separator(ui, x, profile_y + PROFILE_H + HEADER_SPACING, OVERLAY_W);
        let sort = self.sort.sprite(ui);
        draw_icon_button(
            ui,
            self.sort_rect(),
            IconButton {
                look: Look::of(true, hovered == Some(Target::Sort), false),
                icon: sort,
                size: (16.0, 16.0),
            },
        );
        self.edit.draw(ui);
        draw_icon_button(
            ui,
            self.add_rect(),
            IconButton {
                look: Look::of(
                    self.flags.on(Flag::AddActive),
                    hovered == Some(Target::Add),
                    self.flags.on(Flag::AddLoading),
                ),
                icon: ui.assets.friends.send_request,
                size: (15.0, 15.0),
            },
        );
        let _ = y;
    }

    /// `PendingTab`'s search bar on the light background, while there are many requests.
    fn draw_pending_header(&self, ui: &mut Ui) {
        if !self.view.pending_searchable() {
            return;
        }
        let (x, y) = (self.layout.x, self.layout.content_y);
        draw_light_background(
            ui,
            Rect::new(x, y, OVERLAY_W, PENDING_HEADER_H - SEPARATOR_H),
        );
        self.pending_search.draw(ui);
        draw_separator(ui, x, y + PENDING_HEADER_H - SEPARATOR_H, OVERLAY_W);
    }

    /// One element of the current tab.
    fn draw_item(&self, ui: &mut Ui, placed: &Placed, hovered: Option<Target>) {
        let rect = self.placed_rect(placed);
        match &placed.item {
            Item::Loading(key) => {
                let message = ui.tr(key);
                let width = ui.text_width(message).trunc();
                let center = rect.x + (rect.w / 2.0).trunc();
                ui.text(
                    message,
                    center - (width / 2.0).trunc(),
                    rect.y + 2.0,
                    [1.0; 4],
                );
                let millis = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                let dots = loading_dots(millis);
                let dots_w = ui.text_width(dots);
                ui.text(
                    dots,
                    center - (dots_w / 2.0).trunc(),
                    rect.bottom() - 9.0 - 2.0,
                    DOTS_COLOR,
                );
            }
            Item::Text { lines, .. } => draw_text(ui, lines, rect),
            Item::Illustration => ui.sprite(ui.assets.friends.illustration, rect),
            Item::Friend(_) | Item::Incoming(_) | Item::Outgoing(_) => {
                self.draw_entry(ui, placed, rect, hovered);
            }
        }
    }

    /// `FriendEntry`, `IncomingEntry`, `OutgoingEntry`.
    fn draw_entry(&self, ui: &mut Ui, placed: &Placed, rect: Rect, hovered: Option<Target>) {
        let View::Lists {
            friends,
            incoming,
            outgoing,
            ..
        } = &self.view
        else {
            return;
        };
        let (dto, status): (&FriendDto, Option<PlayerStatus>) = match placed.item {
            Item::Friend(i) => (&friends[i].dto, Some(friends[i].status)),
            Item::Incoming(i) => (&incoming[i], None),
            Item::Outgoing(i) => (&outgoing[i], None),
            _ => return,
        };
        let id = dto.profile_id;
        let row_hovered = rect.contains(self.mouse.0, self.mouse.1)
            && self.scroll().area().contains(self.mouse.0, self.mouse.1);
        draw_entry(
            ui,
            rect,
            (id, &dto.name),
            status,
            EntryState {
                hovered: row_hovered,
                focused: self.focused == Some(id),
                profile_hovered: hovered == Some(Target::Entry(id, EntryButton::Profile)),
                removed: false,
            },
        );
        for (id, button, button_rect) in self.entry_buttons(&placed.item, rect) {
            let sprites = &ui.assets.friends;
            let lit = hovered == Some(Target::Entry(id, button));
            let active = self.button_active(id, button);
            let (icon, size) = match button {
                EntryButton::Profile => continue,
                EntryButton::Accept => (sprites.accept[usize::from(active && lit)], (18.0, 18.0)),
                EntryButton::Decline => (sprites.reject[usize::from(active && lit)], (18.0, 18.0)),
                EntryButton::Revoke => (sprites.cancel, (12.0, 12.0)),
            };
            draw_icon_button(
                ui,
                button_rect,
                IconButton {
                    look: Look::of(active, lit, self.button_loading(id, button)),
                    icon,
                    size,
                },
            );
        }
    }

    /// The tooltip of what the mouse is over.
    fn draw_tooltip(&self, ui: &mut Ui, sharing: PresenceSharing, hovered: Option<Target>) {
        let (key, rect) = match hovered {
            Some(Target::Add) => {
                let key = if self.flags.on(Flag::AddLoading) {
                    "gui.friends.button.loading"
                } else {
                    "gui.friends.send_request"
                };
                (key, self.add_rect())
            }
            Some(Target::Sort) => (self.sort.key(), self.sort_rect()),
            Some(Target::ProfileName) => ("chat.copy", self.profile_rects(ui.font()).name),
            Some(Target::Presence) => {
                // `PresenceSharing.getTooltip`: the name, then the description in gray.
                let mut text = StyledText::default();
                text.push(ui.tr(sharing.name_key()), &TextStyle::default());
                text.push("\n", &TextStyle::default());
                text.push(
                    ui.tr(sharing.description_key()),
                    &TextStyle {
                        color: Some(super::GRAY),
                        ..TextStyle::default()
                    },
                );
                ui.widget_tooltip_styled(&text, self.mouse, self.presence_rect());
                return;
            }
            Some(Target::Entry(id, button)) => {
                let Some(rect) = self.button_rect(id, button) else {
                    return;
                };
                let key = if self.button_loading(id, button) {
                    "gui.friends.button.loading"
                } else {
                    button.tooltip()
                };
                (key, rect)
            }
            _ => return,
        };
        let text = ui.tr(key);
        ui.widget_tooltip(text, self.mouse, rect);
    }

    /// Where a row's button is now.
    fn button_rect(&self, id: Uuid, button: EntryButton) -> Option<Rect> {
        self.content().items.iter().find_map(|placed| {
            let rect = self.placed_rect(placed);
            self.entry_buttons(&placed.item, rect)
                .into_iter()
                .find(|&(i, b, _)| i == id && b == button)
                .map(|(_, _, r)| r)
        })
    }

    /// The box's responder: the state follows its text, the list its filter.
    fn edited(&mut self, before: &str) {
        let list = Self::friends().map(|f| f.list_state());
        self.apply_state(self.input_state(), list);
        // `FriendsListFilter.updateSearchFilter`: only a different filter refreshes.
        if !self.value().eq_ignore_ascii_case(before) {
            self.refresh();
        }
    }

    /// The edit boxes' positions.
    fn place_boxes(&mut self) {
        self.edit.set_position(
            self.layout.x + LIST_MARGIN + BUTTON + INPUT_SPACING,
            self.input_y(),
        );
        self.pending_search.set_position(
            self.layout.x + LIST_MARGIN,
            self.layout.content_y + SEARCH_PAD_Y,
        );
    }

    /// The focused box, as the tab shows it.
    fn typing(&self) -> bool {
        match self.tab {
            Tab::Friends => self.edit.focused(),
            Tab::Pending => self.pending_search.focused(),
        }
    }
}

/// `PresenceSharing`'s place in [`crate::screens::friends::FriendsSprites::presence`].
fn presence_index(sharing: PresenceSharing) -> usize {
    match sharing {
        PresenceSharing::None => 0,
        PresenceSharing::Limited => 1,
        PresenceSharing::All => 2,
    }
}

/// `AddFriendWidget.getInvalidInputReason`.
fn invalid_input_reason(friends: &Friends, name: &str, lang: &Lang) -> Option<String> {
    let contains = |list: &[FriendDto]| list.iter().any(|dto| dto.name.eq_ignore_ascii_case(name));
    if friends.profile().name.eq_ignore_ascii_case(name) {
        return Some(
            lang.get("gui.friends.validation.cannot_add_self")
                .to_owned(),
        );
    }
    let key = if contains(&friends.friends()) {
        "gui.friends.validation.already_friend"
    } else if contains(&friends.outgoing_requests()) {
        "gui.friends.validation.already_outgoing"
    } else if contains(&friends.incoming_requests()) {
        "gui.friends.validation.already_incoming"
    } else {
        return None;
    };
    Some(lang.format(key, &[name]))
}

/// Centred lines inside a `FocusableTextWidget`'s padding.
fn draw_text(ui: &mut Ui, lines: &[StyledText], rect: Rect) {
    let center = rect.x + (rect.w / 2.0).trunc();
    for (i, line) in lines.iter().enumerate() {
        let width = ui.styled_width(line);
        let y = rect.y + 4.0 + i.nearest_as::<f32>() * 9.0;
        ui.styled(line, center - (width / 2.0).trunc(), y, [1.0; 3]);
    }
}

/// Whether `(x, y)` is on a link of a text element.
fn link_at(
    font: &crate::text::font::Font,
    lines: &[StyledText],
    rect: Rect,
    x: f32,
    y: f32,
) -> bool {
    let center = rect.x + (rect.w / 2.0).trunc();
    let row = ((y - rect.y - 4.0) / 9.0).floor();
    if row < 0.0 {
        return false;
    }
    let Some(line) = lines.get(row.saturating_as::<usize>()) else {
        return false;
    };
    let left = center - (text::width(font, line) / 2.0).trunc();
    text::style_at(font, line, x - left).is_some_and(|style| style.click.is_some())
}

impl Screen for FriendsOverlayScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        self.layout = PanelLayout::new(ctx.size());
        self.texts = Texts::new(ctx.lang, &ctx.assets.font);
        self.place_boxes();
        self.rebuild();
    }

    /// `tick` (the own status), the list's update listener, the actions' results.
    fn tick(&mut self) {
        let Some(friends) = Self::friends() else {
            return;
        };
        self.own_status = friends.public_presence();
        let mut refresh = self.finish_actions(&friends);
        let updates = friends.updates();
        if updates != self.seen_updates {
            self.seen_updates = updates;
            refresh = true;
        }
        if refresh {
            self.refresh();
        }
        let presence = friends.presence_updates();
        if presence != self.seen_presence {
            self.seen_presence = presence;
            self.view.apply_presence(&friends.latest_presence());
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.edit.update_hover(x, y);
        self.pending_search.update_hover(x, y);
        self.friends_scroll.on_mouse_move(x, y);
        self.pending_scroll.on_mouse_move(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.friends_scroll.on_mouse_up();
        self.pending_scroll.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.scroll_mut().on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        if let Some(cursor) = self.scroll().cursor() {
            return cursor;
        }
        let (x, y) = self.mouse;
        match self.target_at(x, y, None) {
            Some(Target::Edit) if self.flags.on(Flag::Editable) => CursorKind::Text,
            Some(Target::PendingSearch) => CursorKind::Text,
            Some(Target::Add) if self.flags.on(Flag::AddActive) => CursorKind::Pointer,
            Some(Target::Entry(id, button)) if self.button_active(id, button) => {
                CursorKind::Pointer
            }
            Some(
                Target::Tab(_)
                | Target::Sort
                | Target::Presence
                | Target::ProfileName
                | Target::Link { .. },
            ) => CursorKind::Pointer,
            _ => CursorKind::Default,
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let target = self.target_at(x, y, Some(&ctx.assets.font));
        if target.is_none() && self.layout.closes_at(x, y) {
            return ScreenAction::Back;
        }
        if target != Some(Target::Edit) {
            self.edit.set_focused(false);
        }
        if target != Some(Target::PendingSearch) {
            self.pending_search.set_focused(false);
        }
        if !matches!(
            target,
            Some(Target::Row(_) | Target::Entry(_, EntryButton::Profile))
        ) {
            self.focused = None;
        }
        if self.scroll_mut().on_click(x, y) {
            return ScreenAction::None;
        }
        match target {
            Some(Target::Tab(tab)) => self.select_tab(tab, ctx),
            Some(Target::Edit) if self.flags.on(Flag::Editable) => {
                self.edit.click(x, y);
            }
            Some(Target::PendingSearch) => {
                self.pending_search.click(x, y);
            }
            Some(Target::Add) if self.flags.on(Flag::AddActive) => {
                ctx.click();
                self.press_add(ctx);
            }
            Some(Target::Sort) => {
                ctx.click();
                self.sort = self.sort.next();
                self.refresh();
            }
            Some(Target::Presence) => {
                ctx.click();
                return ScreenAction::ChangeConfig(Box::new(|config| {
                    config.share_presence = config.share_presence.next();
                }));
            }
            Some(Target::ProfileName) => {
                ctx.click();
                return ScreenAction::Clipboard(self.own.1.clone());
            }
            Some(Target::Entry(id, button)) if self.button_active(id, button) => {
                ctx.click();
                return self.press_entry(id, button);
            }
            // `FriendEntry.mouseClicked`: elsewhere on the row, its profile button
            // takes the focus.
            Some(Target::Row(id)) => self.focused = Some(id),
            Some(Target::Link { footer }) => {
                if footer {
                    ctx.click();
                }
                return ScreenAction::open(privacy_link_screen());
            }
            _ => {}
        }
        ScreenAction::None
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let TextEvent::Tab { .. } = event
            && ctx.modifiers.control
        {
            // `TabNavigationBar.keyPressed`: Control+Tab cycles the two tabs.
            let next = match self.tab {
                Tab::Friends => Tab::Pending,
                Tab::Pending => Tab::Friends,
            };
            self.select_tab(next, ctx);
            return ScreenAction::None;
        }
        if matches!(event, TextEvent::Enter)
            && let Some(id) = self.focused
            && !self.typing()
        {
            ctx.click();
            return self.open_player_options(id);
        }
        match self.tab {
            Tab::Friends => {
                if !self.edit.focused() || !self.flags.on(Flag::Editable) {
                    return ScreenAction::None;
                }
                if matches!(event, TextEvent::Enter) {
                    if self.flags.on(Flag::AddActive) {
                        ctx.click();
                        self.press_add(ctx);
                    }
                    return ScreenAction::None;
                }
                let before = self.value();
                if self.edit.handle(&event) {
                    self.edited(&before);
                }
            }
            Tab::Pending => {
                if !self.pending_search.focused() {
                    return ScreenAction::None;
                }
                let before = self.pending_filter();
                if self.pending_search.handle(&event)
                    && !self.pending_filter().eq_ignore_ascii_case(&before)
                {
                    self.rebuild();
                }
            }
        }
        ScreenAction::None
    }

    /// `TabNavigationBar.keyPressed`: Control and a tab's number selects it.
    fn on_key(&mut self, bind: &InputBind, ctx: &ScreenContext) -> Option<ScreenAction> {
        if !ctx.modifiers.control {
            return None;
        }
        let tab = match bind.name() {
            "key.keyboard.1" => Tab::Friends,
            "key.keyboard.2" => Tab::Pending,
            _ => return None,
        };
        self.select_tab(tab, ctx);
        Some(ScreenAction::None)
    }

    /// `added`: back from the Player Options, the lists again.
    fn on_resume(&mut self, _ctx: &ScreenContext) {
        if let Some(friends) = Self::friends() {
            self.seen_updates = friends.updates();
        }
        self.refresh();
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        if !self.flags.on(Flag::Background) {
            ui.menu_background();
        }
        let title = ui.tr("gui.friends.title");
        ui.title(title, PanelLayout::title_y());
        self.layout.draw_background(ui);
        let hovered = self.target_at(self.mouse.0, self.mouse.1, Some(ui.font()));
        for tab in [Tab::Friends, Tab::Pending] {
            let label = self.tab_label(tab, ui.lang);
            draw_tab(
                ui,
                self.tab_rect(tab),
                &label,
                self.tab == tab,
                hovered == Some(Target::Tab(tab)),
            );
        }
        let sharing = ctx.config.share_presence;
        match self.tab {
            Tab::Friends => self.draw_friends_header(ui, sharing, hovered),
            Tab::Pending => self.draw_pending_header(ui),
        }
        let scroll = self.scroll();
        ui.clip(scroll.area());
        for placed in &self.content().items {
            if scroll.shows(placed.y, placed.h) {
                self.draw_item(ui, placed, hovered);
            }
        }
        ui.unclip();
        scroll.draw_scrollbar(ui);
        self.draw_tooltip(ui, sharing, hovered);
    }

    fn refresh_lang(&mut self, _lang: &Lang) {
        // Laid out again with the font on the next resize.
    }

    fn friends_role(&self) -> FriendsRole {
        FriendsRole::Overlay {
            typing: self.typing(),
        }
    }

    fn draws_screen_below(&self) -> bool {
        self.flags.on(Flag::Background)
    }
}

#[cfg(test)]
impl FriendsOverlayScreen {
    pub(super) fn add_state(&self) -> (bool, bool, bool) {
        (
            self.flags.on(Flag::Editable),
            self.flags.on(Flag::AddActive),
            self.flags.on(Flag::AddLoading),
        )
    }

    pub(super) fn set_view(&mut self, view: View, texts: Texts, size: (f32, f32)) {
        self.view = view;
        self.texts = texts;
        self.layout = PanelLayout::new(size);
        self.place_boxes();
        self.rebuild();
    }

    pub(super) fn apply(&mut self, state: AddState, list: Option<ListState>) {
        self.apply_state(state, list);
    }

    pub(super) fn closes_at(&self, x: f32, y: f32) -> bool {
        self.target_at(x, y, None).is_none() && self.layout.closes_at(x, y)
    }

    pub(super) fn button_at(&self, x: f32, y: f32) -> Option<(Uuid, EntryButton)> {
        match self.target_at(x, y, None) {
            Some(Target::Entry(id, button)) => Some((id, button)),
            _ => None,
        }
    }

    pub(super) fn select(&mut self, tab: Tab) {
        self.tab = tab;
    }

    pub(super) fn layout(&self) -> PanelLayout {
        self.layout
    }

    pub(super) fn shown(&self, filter: &str, sort: SortBy) -> Vec<String> {
        let View::Lists { friends, .. } = &self.view else {
            return Vec::new();
        };
        super::content::shown_friends(friends, filter, sort)
            .into_iter()
            .map(|i| friends[i].dto.name.clone())
            .collect()
    }

    pub(super) fn set_filter(&mut self, text: &str) {
        self.edit.set_value(text);
        self.rebuild();
    }

    pub(super) fn has_item(&self, tab: Tab, wanted: impl Fn(&Item) -> bool) -> bool {
        let content = match tab {
            Tab::Friends => &self.friends_content,
            Tab::Pending => &self.pending_content,
        };
        content.items.iter().any(|placed| wanted(&placed.item))
    }
}
