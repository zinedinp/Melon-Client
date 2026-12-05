//! `FriendsOverlayScreen`: the friends list and the pending requests in a panel
//! over the screen it was opened from.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use melon_assets::i18n::Lang;
use melon_core::bits::Bits;
use melon_core::math::argb;
use melon_net::friends::{ActionPoll, Friends, ListState, Notice, PendingAction};
use melon_services::FriendDto;
use melon_settings::input::InputBind;
use miraculix::cast::Cast;
use uuid::Uuid;

use super::confirm::RemovePopup;
use super::content::{
    Content, ENTRY_H, Item, Placed, Tab, Texts, View, friends_tab, loading_dots, pending_tab,
};
use super::scroll::ScrollArea;
use super::{privacy_link_screen, system_toast};
use crate::screen::{CursorKind, FriendsRole, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::sprite::GuiSprite;
use crate::text::{self, StyledText};
use crate::widgets::edit_box::EditBox;
use crate::widgets::{Rect, Ui, Widget};

/// `OVERLAY_WIDTH`, `TAB_BUTTON_WIDTH`, `TAB_BUTTON_HEIGHT`, `BG_BORDER_WIDTH`.
const OVERLAY_W: f32 = 220.0;
const TAB_W: f32 = 110.0;
const TAB_H: f32 = 20.0;
const BORDER: f32 = 8.0;
/// The tab bar's gap above the panel: `getY() - 20 - 7`.
const TAB_GAP: f32 = 7.0;
/// `AddFriendWidget`'s height: input row, profile row, separator.
const ADD_H: f32 = 44.0;
/// The edit box: `width - 20 - 3 - 16` wide.
const EDIT_W: f32 = OVERLAY_W - 20.0 - 3.0 - 16.0;
/// `AbstractFriendsEntryContainerWidget`: the face, its padding, the buttons.
const FACE: f32 = 24.0;
const BUTTON: f32 = 20.0;
const PADDING: f32 = 4.0;
/// `EditBox`'s default `maxLength`.
const NAME_MAX: usize = 32;
/// `PROFILE_NAME_LABEL`'s colour, the offline status's (`-6250336`).
const LABEL_COLOR: [f32; 4] = argb(0xFFA0_A0A0);
/// The online statuses' colour (`-16711936`).
const ONLINE_COLOR: [f32; 4] = argb(0xFF00_FF00);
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

/// An entry's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum EntryButton {
    /// `FriendEntry`'s remove.
    Remove,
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
            Self::Remove => "gui.friends.unfriend",
            Self::Accept => "gui.friends.accept",
            Self::Decline => "gui.friends.decline",
            Self::Revoke => "gui.friends.cancel_request",
        }
    }
}

/// What the mouse is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Tab(Tab),
    Edit,
    Add,
    ProfileName,
    Entry(Uuid, EntryButton),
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
        /// `startFriendAction`: every entry's buttons are off until the lists come again.
        EntriesDisabled,
        /// The edit box takes text (`setEditable`).
        Editable,
        /// The add button can be pressed.
        AddActive,
        /// The add button shows the loading dots.
        AddLoading,
    }
}

/// A friend action on its way, and whose removal it is.
struct Running {
    action: PendingAction,
    removal: Option<Uuid>,
}

pub struct FriendsOverlayScreen {
    flags: Bits<Flag>,
    /// The layout's top left and the tab area's height (`height - 80`).
    origin: (f32, f32),
    tab_h: f32,
    tab: Tab,
    view: View,
    texts: Texts,
    friends_content: Content,
    pending_content: Content,
    friends_scroll: ScrollArea,
    pending_scroll: ScrollArea,
    edit: EditBox,
    add_tooltip: &'static str,
    /// The friend request being sent.
    sending: Option<PendingAction>,
    /// `pendingTabButton`'s count: incoming requests when the lists last came.
    requests_count: usize,
    /// Buttons pressed (`switchToLoadingAfterPress`), shown loading until the next refresh.
    loading: HashSet<(Uuid, EntryButton)>,
    /// `pendingFriendRemovals`.
    removals: HashSet<Uuid>,
    running: Vec<Running>,
    seen_updates: u64,
    seen_presence: u64,
    /// The remove confirmation's answer: whose removal to start.
    confirmed_removal: Rc<Cell<Option<Uuid>>>,
    /// `minecraft.getUser().getName()` and the profile row's widths.
    profile_name: String,
    label_w: f32,
    name_w: f32,
    mouse: (f32, f32),
}

impl FriendsOverlayScreen {
    /// `new FriendsOverlayScreen(backgroundScreen)`.
    #[must_use]
    pub fn new(has_background: bool) -> Self {
        let friends = melon_net::friends::get();
        let mut edit = EditBox::new("gui.friends.enter_nickname", EDIT_W, BUTTON);
        edit.set_max_length(NAME_MAX);
        let mut screen = Self {
            flags: Bits::NONE.with(Flag::Background, has_background),
            origin: (0.0, 0.0),
            tab_h: 0.0,
            tab: Tab::Friends,
            view: View::Loading,
            texts: Texts::default(),
            friends_content: Content::default(),
            pending_content: Content::default(),
            friends_scroll: ScrollArea::default(),
            pending_scroll: ScrollArea::default(),
            edit,
            add_tooltip: "gui.friends.empty_nickname",
            sending: None,
            requests_count: 0,
            loading: HashSet::new(),
            removals: HashSet::new(),
            running: Vec::new(),
            seen_updates: friends.as_ref().map_or(0, |f| f.updates()),
            seen_presence: friends.as_ref().map_or(0, |f| f.presence_updates()),
            confirmed_removal: Rc::new(Cell::new(None)),
            profile_name: friends
                .as_ref()
                .map_or_default(|f| f.profile().name.clone()),
            label_w: 0.0,
            name_w: 0.0,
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
            AddState::EmptyInput => {
                self.add_tooltip = "gui.friends.empty_nickname";
                (true, false, false)
            }
            AddState::Ready => {
                self.add_tooltip = "gui.friends.send_request";
                (true, list == Some(ListState::Success), false)
            }
            AddState::Sending => {
                self.add_tooltip = "gui.friends.button.loading";
                (false, false, true)
            }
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

    /// `AddFriendWidget.getValue`.
    fn value(&self) -> String {
        self.edit.value().trim().to_owned()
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
        self.view = View::of(
            state,
            friends.friends(),
            friends.incoming_requests(),
            friends.outgoing_requests(),
            &friends.latest_presence(),
        );
        // New entries: their buttons on again, only removals still loading.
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
        self.rebuild();
    }

    /// The tabs' contents laid out again.
    fn rebuild(&mut self) {
        let (x, y) = self.origin;
        let h = self.tab_h;
        self.friends_content = friends_tab(&self.view, &self.texts, h - ADD_H);
        self.pending_content = pending_tab(&self.view, &self.texts, h);
        self.friends_scroll.set(
            Rect::new(x, y + ADD_H, OVERLAY_W, h - ADD_H),
            self.friends_content.height,
        );
        self.pending_scroll
            .set(Rect::new(x, y, OVERLAY_W, h), self.pending_content.height);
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
            area.x + BORDER + placed.x,
            area.y - self.scroll().offset() + placed.y,
            placed.w,
            placed.h,
        )
    }

    fn tab_rect(&self, tab: Tab) -> Rect {
        let (x, y) = self.origin;
        let offset = match tab {
            Tab::Friends => 0.0,
            Tab::Pending => TAB_W,
        };
        Rect::new(x + offset, y - TAB_H - TAB_GAP, TAB_W, TAB_H)
    }

    fn add_rect(&self) -> Rect {
        let (x, y) = self.origin;
        Rect::new(x + BORDER + EDIT_W + 3.0, y + 3.0, BUTTON, BUTTON)
    }

    fn profile_name_rect(&self) -> Rect {
        let (x, y) = self.origin;
        Rect::new(x + BORDER + self.label_w, y + 29.0, self.name_w, 9.0)
    }

    /// An entry's buttons and where they are, right to left.
    fn entry_buttons(&self, item: &Item, rect: Rect) -> Vec<(Uuid, EntryButton, Rect)> {
        let View::Lists {
            friends,
            incoming,
            outgoing,
        } = &self.view
        else {
            return Vec::new();
        };
        let right = Rect::new(rect.right() - BUTTON, rect.y + PADDING, BUTTON, BUTTON);
        let left = Rect::new(right.x - BUTTON - PADDING, right.y, BUTTON, BUTTON);
        match *item {
            Item::Friend(i) => vec![(friends[i].dto.profile_id, EntryButton::Remove, right)],
            Item::Incoming(i) => {
                let id = incoming[i].profile_id;
                vec![
                    (id, EntryButton::Decline, right),
                    (id, EntryButton::Accept, left),
                ]
            }
            Item::Outgoing(i) => vec![(outgoing[i].profile_id, EntryButton::Revoke, right)],
            _ => Vec::new(),
        }
    }

    /// Whether an entry's button shows loading.
    fn button_loading(&self, id: Uuid, button: EntryButton) -> bool {
        self.loading.contains(&(id, button))
            || (button == EntryButton::Remove && self.removals.contains(&id))
    }

    /// `SpriteIconButton.isActive`.
    fn button_active(&self, id: Uuid, button: EntryButton) -> bool {
        !self.flags.on(Flag::EntriesDisabled) && !self.button_loading(id, button)
    }

    /// What is under `(x, y)`.
    fn target_at(&self, x: f32, y: f32, font: Option<&crate::text::font::Font>) -> Option<Target> {
        for tab in [Tab::Friends, Tab::Pending] {
            if self.tab_rect(tab).contains(x, y) {
                return Some(Target::Tab(tab));
            }
        }
        if self.tab == Tab::Friends {
            if self.edit.contains(x, y) {
                return Some(Target::Edit);
            }
            if self.add_rect().contains(x, y) {
                return Some(Target::Add);
            }
            if self.profile_name_rect().contains(x, y) {
                return Some(Target::ProfileName);
            }
        }
        let area = self.scroll().area();
        if !area.contains(x, y) {
            return None;
        }
        for placed in &self.content().items {
            let rect = self.placed_rect(placed);
            if !rect.contains(x, y) {
                continue;
            }
            if let Item::Text { lines, footer } = &placed.item {
                let font = font?;
                return link_at(font, lines, rect, x, y)
                    .then_some(Target::Link { footer: *footer });
            }
            return self
                .entry_buttons(&placed.item, rect)
                .into_iter()
                .find(|(_, _, button)| button.contains(x, y))
                .map(|(id, button, _)| Target::Entry(id, button));
        }
        None
    }

    /// `TabManager.setCurrentTab(tab, true)`.
    fn select_tab(&mut self, tab: Tab, ctx: &ScreenContext) {
        if self.tab != tab {
            ctx.click();
            self.tab = tab;
            self.edit.set_focused(false);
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

    /// An entry's button pressed.
    fn press_entry(&mut self, id: Uuid, button: EntryButton) -> ScreenAction {
        let Some(friends) = Self::friends() else {
            return ScreenAction::None;
        };
        let action = match button {
            EntryButton::Remove => {
                return ScreenAction::open(RemovePopup::new(
                    id,
                    Rc::clone(&self.confirmed_removal),
                ));
            }
            EntryButton::Accept => friends.accept_incoming_friend_request(id),
            EntryButton::Decline => friends.decline_incoming_friend_request(id),
            EntryButton::Revoke => friends.revoke_outgoing_friend_request(id),
        };
        self.start_action(id, button);
        self.running.push(Running {
            action,
            removal: None,
        });
        ScreenAction::None
    }

    /// `startFriendAction`, the pressed button loading.
    fn start_action(&mut self, id: Uuid, button: EntryButton) {
        self.loading.insert((id, button));
        self.flags.set(Flag::EntriesDisabled, true);
    }

    /// The remove confirmation's Remove: the removal starts.
    fn start_removal(&mut self, id: Uuid) {
        let Some(friends) = Self::friends() else {
            return;
        };
        self.start_action(id, EntryButton::Remove);
        self.removals.insert(id);
        self.running.push(Running {
            action: friends.remove_friend(id),
            removal: Some(id),
        });
    }

    /// The actions that finished: `thenAcceptAsync(refreshLists)`, `exceptionally(onActionFailed)`.
    fn finish_actions(&mut self, friends: &Friends) -> bool {
        let mut refresh = false;
        let mut failed = false;
        self.running.retain(|running| match running.action.poll() {
            ActionPoll::Running => true,
            done => {
                if let Some(id) = running.removal {
                    self.removals.remove(&id);
                }
                failed |= done == ActionPoll::Failed;
                refresh = true;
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
            refresh = true;
        }
        refresh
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

    /// `FriendsOverlayTabButton.extractWidgetRenderState`.
    fn draw_tab(&self, ui: &mut Ui, tab: Tab, hovered: bool) {
        let rect = self.tab_rect(tab);
        let selected = self.tab == tab;
        ui.sprite(ui.assets.friends.tab.get(selected, hovered), rect);
        let label = self.tab_label(tab, ui.lang);
        let width = ui.text_width(&label);
        if selected {
            let underline = width.min(rect.w - 4.0);
            let left = rect.x + ((rect.w - underline) / 2.0).trunc();
            ui.fill(
                Rect::new(left, rect.bottom() - 2.0, underline, 1.0),
                [1.0; 4],
            );
        }
        let top = rect.y + if selected { 0.0 } else { 1.0 };
        let text_y = ((top + rect.bottom() - 9.0) / 2.0).trunc() + 1.0;
        let center = ((rect.x + 1.0 + rect.right() - 1.0) / 2.0).trunc();
        ui.clip(Rect::new(rect.x + 1.0, rect.y, rect.w - 2.0, rect.h));
        ui.text(&label, center - (width / 2.0).trunc(), text_y, [1.0; 4]);
        ui.unclip();
    }

    /// `AddFriendWidget`: the box, the button, the profile row, the separator.
    fn draw_add(&self, ui: &mut Ui, hovered: Option<Target>) {
        let (x, y) = self.origin;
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
        let label = ui.tr("gui.friends.my_profile_name");
        ui.text(label, x + BORDER, y + 29.0, LABEL_COLOR);
        let name = self.profile_name_rect();
        if hovered == Some(Target::ProfileName) {
            let mut underlined = crate::text::TextStyle::default();
            underlined
                .formats
                .set(crate::text::Format::Underlined, true);
            let mut text = StyledText::default();
            text.push(&self.profile_name, &underlined);
            ui.styled(&text, name.x, name.y, [1.0; 3]);
        } else {
            ui.text(&self.profile_name, name.x, name.y, [1.0; 4]);
        }
        ui.sprite(
            ui.assets.friends.list_separator_top,
            Rect::new(x, y + 42.0, OVERLAY_W, 2.0),
        );
    }

    /// One element of the current tab.
    fn draw_item(&self, ui: &mut Ui, placed: &Placed, hovered: Option<Target>) {
        let rect = self.placed_rect(placed);
        match &placed.item {
            Item::Loading(key) => {
                let message = ui.tr(key);
                let width = ui.text_width(message).trunc();
                let left = rect.x + ((rect.w - width) / 2.0).trunc();
                let center = left + (width / 2.0).trunc();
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

    /// `AbstractFriendsEntryContainerWidget` and its subclasses.
    fn draw_entry(&self, ui: &mut Ui, placed: &Placed, rect: Rect, hovered: Option<Target>) {
        let View::Lists {
            friends,
            incoming,
            outgoing,
        } = &self.view
        else {
            return;
        };
        let (dto, status): (&FriendDto, Option<Option<_>>) = match placed.item {
            Item::Friend(i) => (&friends[i].dto, Some(friends[i].status)),
            Item::Incoming(i) => (&incoming[i], None),
            Item::Outgoing(i) => (&outgoing[i], None),
            _ => return,
        };
        let skin = crate::skin_cache::skin(dto.profile_id, ui.assets);
        let face_y = rect.y + ((ENTRY_H - FACE) / 2.0).trunc();
        crate::face::draw_face(
            ui.draw_list,
            skin,
            [rect.x, face_y],
            FACE,
            true,
            false,
            [1.0; 4],
        );
        let text_x = rect.x + FACE + PADDING;
        let name_y = rect.y + (ENTRY_H / if status.is_some() { 3.0 } else { 2.0 }).trunc() - 4.0;
        ui.text(&dto.name, text_x, name_y, [1.0; 4]);
        if let Some(status) = status {
            let (text, color) = match melon_net::friends::status_key(status) {
                Some(key) => (ui.tr(key), ONLINE_COLOR),
                None => (ui.tr("gui.friends.presence.status.offline"), LABEL_COLOR),
            };
            ui.text(text, text_x, name_y + 9.0 + 2.0, color);
        }
        for (id, button, button_rect) in self.entry_buttons(&placed.item, rect) {
            let sprites = &ui.assets.friends;
            let lit = hovered == Some(Target::Entry(id, button));
            let active = self.button_active(id, button);
            let (icon, size) = match button {
                EntryButton::Remove => (sprites.remove, (13.0, 11.0)),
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
    fn draw_tooltip(&self, ui: &mut Ui, hovered: Option<Target>) {
        let (key, rect) = match hovered {
            Some(Target::Add) => (self.add_tooltip, self.add_rect()),
            Some(Target::ProfileName) => {
                ("gui.friends.copy_to_clipboard", self.profile_name_rect())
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

    /// Where an entry's button is now.
    fn button_rect(&self, id: Uuid, button: EntryButton) -> Option<Rect> {
        self.content().items.iter().find_map(|placed| {
            let rect = self.placed_rect(placed);
            self.entry_buttons(&placed.item, rect)
                .into_iter()
                .find(|&(i, b, _)| i == id && b == button)
                .map(|(_, _, r)| r)
        })
    }

    /// The panel's bounds for `mouseClicked`: outside them a click closes it.
    fn in_panel(&self, x: f32, y: f32) -> bool {
        let (left, top) = self.origin;
        x >= left - BORDER
            && x <= left + OVERLAY_W + BORDER
            && y >= self.tab_rect(Tab::Friends).y
            && y <= top + self.tab_h + 2.0 * BORDER
    }

    /// The box's responder: the state follows its text.
    fn edited(&mut self) {
        let list = Self::friends().map(|f| f.list_state());
        self.apply_state(self.input_state(), list);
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

/// How a `SpriteIconButton` looks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Normal,
    Hovered,
    Inactive,
    /// `LoadingButton`'s loading sprite over an inactive button.
    Loading,
}

impl Look {
    fn of(active: bool, hovered: bool, loading: bool) -> Self {
        if loading {
            Self::Loading
        } else if !active {
            Self::Inactive
        } else if hovered {
            Self::Hovered
        } else {
            Self::Normal
        }
    }
}

/// A `SpriteIconButton` as drawn.
#[derive(Clone, Copy)]
struct IconButton {
    look: Look,
    icon: GuiSprite,
    size: (f32, f32),
}

/// `SpriteIconButton.CenteredIcon.extractContents`.
fn draw_icon_button(ui: &mut Ui, rect: Rect, button: IconButton) {
    let textures = ui.assets.button_textures;
    if button.look == Look::Loading {
        ui.sprite(textures.disabled, rect);
        let loading = ui.assets.friends.loading;
        let x = rect.x + ((rect.w - 5.0) / 2.0).trunc();
        let y = rect.y + ((rect.h - 2.0) / 2.0).trunc();
        ui.sprite(loading, Rect::new(x, y, 5.0, 2.0));
        return;
    }
    let background = match button.look {
        Look::Inactive | Look::Loading => textures.disabled,
        Look::Hovered => textures.highlighted,
        Look::Normal => textures.normal,
    };
    ui.sprite(background, rect);
    let (w, h) = button.size;
    let x = rect.x + (rect.w / 2.0).trunc() - (w / 2.0).trunc();
    let y = rect.y + (rect.h / 2.0).trunc() - (h / 2.0).trunc();
    ui.sprite(button.icon, Rect::new(x, y, w, h));
}

impl Screen for FriendsOverlayScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.tab_h = height - 80.0;
        self.origin = (
            ((width - OVERLAY_W) / 2.0).trunc(),
            ((height - self.tab_h) / 2.0).trunc(),
        );
        let (x, y) = self.origin;
        self.edit.set_position(x + BORDER, y + 3.0);
        self.texts = Texts::new(ctx.lang, &ctx.assets.font);
        self.label_w = ctx
            .assets
            .font
            .text_width(ctx.lang.get("gui.friends.my_profile_name"));
        self.name_w = ctx.assets.font.text_width(&self.profile_name);
        self.rebuild();
    }

    /// `tick`, the list's update listener, the actions' results.
    fn tick(&mut self) {
        let Some(friends) = Self::friends() else {
            return;
        };
        friends.try_update_presence();
        let mut refresh = self.finish_actions(&friends);
        let updates = friends.updates();
        if updates != self.seen_updates {
            self.seen_updates = updates;
            refresh |= friends.friend_list_enabled();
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

    fn poll(&mut self) -> ScreenAction {
        ScreenAction::None
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.edit.update_hover(x, y);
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
            Some(Target::Add) if self.flags.on(Flag::AddActive) => CursorKind::Pointer,
            Some(Target::Entry(id, button)) if self.button_active(id, button) => {
                CursorKind::Pointer
            }
            Some(Target::Tab(_) | Target::ProfileName | Target::Link { .. }) => CursorKind::Pointer,
            _ => CursorKind::Default,
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if !self.in_panel(x, y) {
            return ScreenAction::Back;
        }
        let target = self.target_at(x, y, Some(&ctx.assets.font));
        if target != Some(Target::Edit) {
            self.edit.set_focused(false);
        }
        if self.scroll_mut().on_click(x, y) {
            return ScreenAction::None;
        }
        match target {
            Some(Target::Tab(tab)) => self.select_tab(tab, ctx),
            Some(Target::Edit) if self.flags.on(Flag::Editable) => {
                self.edit.click(x, y);
            }
            Some(Target::Add) if self.flags.on(Flag::AddActive) => {
                ctx.click();
                self.press_add(ctx);
            }
            Some(Target::ProfileName) => {
                ctx.click();
                return ScreenAction::Clipboard(self.profile_name.clone());
            }
            Some(Target::Entry(id, button)) if self.button_active(id, button) => {
                ctx.click();
                return self.press_entry(id, button);
            }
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
        if self.tab != Tab::Friends || !self.edit.focused() || !self.flags.on(Flag::Editable) {
            return ScreenAction::None;
        }
        if matches!(event, TextEvent::Enter) {
            if self.flags.on(Flag::AddActive) {
                ctx.click();
                self.press_add(ctx);
            }
            return ScreenAction::None;
        }
        if self.edit.handle(&event) {
            self.edited();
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

    fn on_resume(&mut self, _ctx: &ScreenContext) {
        if let Some(id) = self.confirmed_removal.take() {
            self.start_removal(id);
        }
        // The list's listener only refreshes while the overlay is the screen.
        if let Some(friends) = Self::friends() {
            self.seen_updates = friends.updates();
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        if !self.flags.on(Flag::Background) {
            ui.menu_background();
        }
        let (x, y) = self.origin;
        ui.sprite(
            ui.assets.friends.background,
            Rect::new(
                x - BORDER,
                y - BORDER,
                OVERLAY_W + 2.0 * BORDER,
                self.tab_h + 2.0 * BORDER + 1.0,
            ),
        );
        let hovered = self.target_at(self.mouse.0, self.mouse.1, Some(ui.font()));
        for tab in [Tab::Friends, Tab::Pending] {
            self.draw_tab(ui, tab, hovered == Some(Target::Tab(tab)));
        }
        if self.tab == Tab::Friends {
            self.draw_add(ui, hovered);
        }
        let scroll = self.scroll();
        let area = scroll.area();
        ui.clip(area);
        for placed in &self.content().items {
            if scroll.shows(placed.y, placed.h) {
                self.draw_item(ui, placed, hovered);
            }
        }
        ui.unclip();
        scroll.draw_scrollbar(ui);
        self.draw_tooltip(ui, hovered);
    }

    fn refresh_lang(&mut self, _lang: &Lang) {
        // Laid out again with the font on the next resize.
    }

    fn friends_role(&self) -> FriendsRole {
        FriendsRole::Overlay {
            typing: self.edit.focused(),
        }
    }

    fn draws_screen_below(&self) -> bool {
        self.flags.on(Flag::Background)
    }
}

/// [`CONTENT_W`] for the tests.
#[cfg(test)]
pub(super) const ENTRY_W: f32 = super::content::CONTENT_W;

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
        self.tab_h = size.1 - 80.0;
        self.origin = (
            ((size.0 - OVERLAY_W) / 2.0).trunc(),
            ((size.1 - self.tab_h) / 2.0).trunc(),
        );
        self.rebuild();
    }

    pub(super) fn apply(&mut self, state: AddState, list: Option<ListState>) {
        self.apply_state(state, list);
    }

    pub(super) fn closes_at(&self, x: f32, y: f32) -> bool {
        !self.in_panel(x, y)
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
}
