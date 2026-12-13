//! `PlayerOptionsScreen` and `FriendOptionsScreen` (26.4): one player's portrait and
//! profile, and what can be done with them: befriend or unfriend, mute, report.

use std::cell::Cell;
use std::rc::Rc;

use melon_net::friends::PendingAction;
use melon_net::friends::{ActionPoll, FriendAction, FriendState, Friends, ListState, Notice};
use melon_protocol::component::Component;
use melon_services::PresenceStatus;
use uuid::Uuid;

use super::feed::{Feed, SkinRef, SocialFeed};
use super::list::PlayerRow;
use super::popup::RemovePopup;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::friends::panel::{Look, PlayerStatus, ProfileRects, draw_profile};
use crate::screens::reporting::context::context;
use crate::screens::reporting::draft::draft_report_handled_if;
use crate::screens::reporting::player::ReportPlayerScreen;
use crate::screens::reporting::ui::draw_flat_skin_scaled;
use crate::sprite::GuiSprite;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, HeaderFooter};
use crate::widgets::{Rect, Ui};

/// `HEADER_HEIGHT`, `FOOTER_HEIGHT`.
const LAYOUT: HeaderFooter = HeaderFooter::new(21.0, 33.0);
/// `HORIZONTAL_SPACING`, `VERTICAL_SPACING`, `PROFILE_BOTTOM_PADDING`.
const HORIZONTAL_SPACING: f32 = 10.0;
const VERTICAL_SPACING: f32 = 6.0;
const PROFILE_BOTTOM_PADDING: f32 = 14.0;
/// `BIG_BUTTON_WIDTH`, `SMALL_BUTTON_WIDTH`, `SMALL_BUTTON_SPACING`.
const BIG_BUTTON_W: f32 = 200.0;
const SMALL_BUTTON_W: f32 = 98.0;
const SMALL_BUTTON_SPACING: f32 = 4.0;
/// `PLAYER_WIDTH`, `PLAYER_HEIGHT`: the `EntityPortraitWidget`.
pub(crate) const PORTRAIT_W: f32 = 110.0;
pub(crate) const PORTRAIT_H: f32 = 160.0;
/// The flat portrait's GUI pixels per skin pixel: the model's 1.875 blocks at the
/// widget's `height * 0.45` pixels a block, to whole pixels.
const PORTRAIT_SCALE: f32 = 4.0;
/// The buttons' column: the profile, its padding, then three buttons.
const COLUMN_H: f32 = crate::screens::friends::panel::PROFILE_H
    + PROFILE_BOTTOM_PADDING
    + (VERTICAL_SPACING + BUTTON_H) * 3.0;
/// `OutgoingEntry.REVOKE_SPRITE`'s and `IncomingEntry`'s sprite sizes,
/// `DRAFT_REPORT_SPRITE`'s.
const REVOKE_ICON: (f32, f32) = (12.0, 12.0);
const ANSWER_ICON: (f32, f32) = (18.0, 18.0);
const DRAFT_ICON: (f32, f32) = (15.0, 15.0);

/// Where the screen's parts are.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct OptionsLayout {
    pub(crate) portrait: Rect,
    /// `PlayerProfileWidget`'s top left.
    pub(crate) profile: (f32, f32),
    /// `friendButton`, and `acceptFriendButton`/`declineFriendButton` in its place.
    pub(crate) friend: Rect,
    pub(crate) accept: Rect,
    pub(crate) decline: Rect,
    pub(crate) mute: Rect,
    pub(crate) report: Rect,
    /// The footer's Done.
    pub(crate) done: Rect,
}

impl OptionsLayout {
    /// `init`/`repositionElements` for a screen `size` big, the profile widget
    /// `profile_w` wide: the portrait and the column beside it centred between
    /// header and footer (`FrameLayout.centerInRectangle`), the column's widgets
    /// on its left.
    #[must_use]
    pub(crate) fn new((width, height): (f32, f32), profile_w: f32) -> Self {
        let column_w = BIG_BUTTON_W.max(profile_w);
        let contents_w = PORTRAIT_W + HORIZONTAL_SPACING + column_w;
        let contents_h = PORTRAIT_H.max(COLUMN_H);
        let between_h = LAYOUT.bottom(height) - LAYOUT.top();
        let x = ((width - contents_w) / 2.0).trunc();
        let y = LAYOUT.top() + ((between_h - contents_h) / 2.0).trunc();
        // `alignVerticallyMiddle` in the row.
        let portrait_y = y + ((contents_h - PORTRAIT_H) / 2.0).trunc();
        let column_x = x + PORTRAIT_W + HORIZONTAL_SPACING;
        let column_y = y + ((contents_h - COLUMN_H) / 2.0).trunc();
        let button = |row: f32| {
            let top = column_y
                + crate::screens::friends::panel::PROFILE_H
                + PROFILE_BOTTOM_PADDING
                + VERTICAL_SPACING
                + row * (BUTTON_H + VERTICAL_SPACING);
            Rect::new(column_x, top, BIG_BUTTON_W, BUTTON_H)
        };
        let friend = button(0.0);
        Self {
            portrait: Rect::new(x, portrait_y, PORTRAIT_W, PORTRAIT_H),
            profile: (column_x, column_y),
            friend,
            accept: Rect::new(friend.x, friend.y, SMALL_BUTTON_W, BUTTON_H),
            decline: Rect::new(
                friend.x + SMALL_BUTTON_W + SMALL_BUTTON_SPACING,
                friend.y,
                SMALL_BUTTON_W,
                BUTTON_H,
            ),
            mute: button(1.0),
            report: button(2.0),
            done: Rect::new(
                ((width - BIG_BUTTON_W) / 2.0).trunc(),
                LAYOUT.footer_button_y(height),
                BIG_BUTTON_W,
                BUTTON_H,
            ),
        }
    }
}

/// What `friendButton` says: `setMessage` and `setDisplayState` (the cancel icon
/// with Cancel Friend Request).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FriendLabel {
    #[default]
    SendRequest,
    Unfriend,
    CancelRequest,
}

impl FriendLabel {
    fn key(self) -> &'static str {
        match self {
            Self::SendRequest => "gui.player_options.send_request",
            Self::Unfriend => "gui.player_options.unfriend",
            Self::CancelRequest => "gui.player_options.cancel_request",
        }
    }
}

/// `friendButton`, or for a request received `acceptFriendButton` and
/// `declineFriendButton` in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FriendButtons {
    Single {
        label: FriendLabel,
        active: bool,
        loading: bool,
    },
    Incoming {
        active: bool,
        accept_loading: bool,
        decline_loading: bool,
    },
}

impl FriendButtons {
    /// `isActive`, loading or not.
    fn friend_live(self) -> bool {
        matches!(
            self,
            Self::Single {
                active: true,
                loading: false,
                ..
            }
        )
    }

    fn answer_live(self, accept: bool) -> bool {
        match self {
            Self::Incoming {
                active,
                accept_loading,
                decline_loading,
            } => {
                active
                    && !if accept {
                        accept_loading
                    } else {
                        decline_loading
                    }
            }
            Self::Single { .. } => false,
        }
    }
}

/// `refreshState`'s friend buttons (`updateFriendButtons`, `setFriendButtonStates`):
/// `listed` is where this account stands with the player and what is being done
/// with them, while the friends list is loaded (`SUCCESS`); `label` what the
/// button said before, kept while it isn't.
#[must_use]
pub(crate) fn friend_buttons(
    listed: Option<(FriendState, Option<FriendAction>)>,
    label: FriendLabel,
) -> FriendButtons {
    let Some((state, pending)) = listed else {
        return FriendButtons::Single {
            label,
            active: false,
            loading: false,
        };
    };
    let label = match state {
        FriendState::Friends => FriendLabel::Unfriend,
        FriendState::NotFriends => FriendLabel::SendRequest,
        FriendState::RequestSent => FriendLabel::CancelRequest,
        FriendState::RequestReceived => {
            return FriendButtons::Incoming {
                active: pending.is_none(),
                accept_loading: pending == Some(FriendAction::AcceptIncoming),
                decline_loading: pending == Some(FriendAction::DeclineIncoming),
            };
        }
    };
    FriendButtons::Single {
        label,
        active: pending.is_none(),
        loading: matches!(
            pending,
            Some(
                FriendAction::AddFriend | FriendAction::RemoveFriend | FriendAction::RevokeOutgoing
            )
        ),
    }
}

/// What the mouse is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// `PlayerProfileWidget.profileNameButton`: copies the name.
    ProfileName,
    Friend,
    Accept,
    Decline,
    Mute,
    Report,
    Done,
}

/// Where the profile's status comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusFrom {
    /// `PlayerOptionsScreen`: online while in the player list.
    PlayerList,
    /// `FriendOptionsScreen`: the friend's presence.
    Presence,
}

/// What a report can hold of the player (`PlayerEntry`'s).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Reportable {
    /// `chatReportable`.
    chat: bool,
    /// `hasRecentMessages`.
    recent_messages: bool,
}

/// `PlayerOptionsScreen`, or `FriendOptionsScreen` whose status is the friend's
/// presence.
pub struct PlayerOptionsScreen {
    /// The world's players; `None` out of a world.
    feed: Option<Feed>,
    id: Uuid,
    name: String,
    status_from: StatusFrom,
    reportable: Reportable,
    /// `reportingContext.sender().isEnabled()` when opened.
    reporting: bool,
    /// `hasDraftReport`: a draft reports this player.
    has_draft: bool,
    /// `friendState`, as the list last said while loaded.
    friend_state: FriendState,
    label: FriendLabel,
    buttons: FriendButtons,
    /// `isHidden`, for the mute button.
    hidden: bool,
    /// The profile's `PresenceStatusWidget`.
    status: PlayerStatus,
    /// The friend actions started here: a failed one shows the generic toast.
    running: Vec<PendingAction>,
    /// The unfriend popup's answer.
    unfriend: Rc<Cell<bool>>,
    seen_updates: u64,
    seen_presence: u64,
    layout: OptionsLayout,
    /// `profileNameButton`'s width: the name's.
    name_w: f32,
    mouse: (f32, f32),
}

impl PlayerOptionsScreen {
    fn new(
        feed: Option<Feed>,
        (id, name): (Uuid, String),
        status_from: StatusFrom,
        reportable: Reportable,
    ) -> Self {
        let friends = melon_net::friends::get();
        let (reporting, has_draft) = {
            let reporting = context();
            (reporting.enabled(), reporting.has_draft_for(id))
        };
        let mut screen = Self {
            feed,
            id,
            name,
            status_from,
            reportable,
            reporting,
            has_draft,
            friend_state: FriendState::NotFriends,
            label: FriendLabel::SendRequest,
            buttons: FriendButtons::Single {
                label: FriendLabel::SendRequest,
                active: true,
                loading: true,
            },
            hidden: false,
            status: PlayerStatus::default(),
            running: Vec::new(),
            unfriend: Rc::new(Cell::new(false)),
            seen_updates: friends.as_ref().map_or(0, |f| f.updates()),
            seen_presence: friends.as_ref().map_or(0, |f| f.presence_updates()),
            layout: OptionsLayout::default(),
            name_w: 0.0,
            mouse: (-1.0, -1.0),
        };
        screen.refresh_state();
        screen
    }

    /// `PlayerEntry`'s `PlayerOptionsScreen`: a player of the Other Players list.
    #[must_use]
    pub fn for_player(feed: Feed, row: &PlayerRow) -> Self {
        let reportable = Reportable {
            chat: row.chat_reportable,
            recent_messages: row.recent_messages,
        };
        Self::new(
            Some(feed),
            (row.id, row.name.clone()),
            StatusFrom::PlayerList,
            reportable,
        )
    }

    /// `FriendsOverlayScreen.openPlayerOptions`' `FriendOptionsScreen`: named as
    /// the player list or the chat log has them when they are there.
    #[must_use]
    pub fn for_friend(feed: Option<Feed>, id: Uuid, name: &str) -> Self {
        let chat = SocialFeed::chat_profiles(context().log());
        let from_chat = chat.iter().find(|(known, _)| *known == id);
        let listed = feed.as_ref().and_then(|feed| {
            let feed = feed.borrow();
            feed.online_player(id)
                .map(|player| (player.name.clone(), player.verifiable))
        });
        // Not online and not in the chat: vanilla resolves the profile by id,
        // which the friend's name stands for here.
        let (name, chat, recent_messages) = match (listed, from_chat) {
            (Some((name, verifiable)), _) => (name, verifiable, from_chat.is_some()),
            (None, Some((_, name))) => (name.clone(), true, feed.is_some()),
            (None, None) => (name.to_owned(), true, false),
        };
        let reportable = Reportable {
            chat,
            recent_messages,
        };
        Self::new(feed, (id, name), StatusFrom::Presence, reportable)
    }

    /// `refreshState`.
    fn refresh_state(&mut self) {
        let friends = melon_net::friends::get();
        let listed = friends
            .as_ref()
            .filter(|friends| friends.list_state() == ListState::Success)
            .map(|friends| {
                (
                    friends.friend_state(self.id),
                    friends.pending_action(self.id),
                )
            });
        if let Some((state, _)) = listed {
            self.friend_state = state;
        }
        self.buttons = friend_buttons(listed, self.label);
        if let FriendButtons::Single { label, .. } = self.buttons {
            self.label = label;
        }
        self.hidden = melon_net::social::manager().is_hidden(self.id);
        self.refresh_status(friends.as_deref());
    }

    /// `refreshDisplayedStatus`: online if in the player list; a friend's presence.
    fn refresh_status(&mut self, friends: Option<&Friends>) {
        let visibility = melon_net::social::manager().visibility(self.id);
        let presence = if self.status_from == StatusFrom::Presence {
            friends.map_or(self.status.presence, |friends| {
                friends
                    .latest_presence()
                    .presence
                    .iter()
                    .find(|status| status.profile_id == self.id)
                    .map_or(self.status.presence, |status| status.status)
            })
        } else {
            let online = self
                .feed
                .as_ref()
                .is_some_and(|feed| feed.borrow().online_player(self.id).is_some());
            online.then_some(PresenceStatus::Online)
        };
        self.status = PlayerStatus {
            presence,
            visibility,
        };
    }

    /// A friend action started: its buttons loading until the list comes again.
    fn start(&mut self, action: PendingAction) {
        self.running.push(action);
        self.refresh_state();
    }

    /// `muteOrUnmute`: said in the chat.
    fn mute_or_unmute(&mut self) {
        let mut social = melon_net::social::manager();
        let key = if social.is_hidden(self.id) {
            social.show(self.id);
            "gui.player_options.unmute.feedback"
        } else {
            social.hide(self.id);
            "gui.player_options.mute.feedback"
        };
        drop(social);
        if let Some(feed) = &self.feed {
            let message = Component::translatable(key, vec![Component::text(self.name.clone())]);
            feed.borrow_mut().outbox.push(message);
        }
        self.refresh_state();
    }

    /// `report`: `ReportPlayerScreen`, after the draft reporting this player.
    fn report(&self, ctx: &ScreenContext) -> ScreenAction {
        let blocked = melon_net::social::manager().is_blocked(self.id);
        let chat_disabled_or_blocked = self
            .feed
            .as_ref()
            .is_some_and(|feed| !feed.borrow().receives_player_chat)
            || blocked;
        let feed = self.feed.clone().unwrap_or_default();
        let row = PlayerRow {
            id: self.id,
            name: self.name.clone(),
            removed: false,
            recent_messages: self.reportable.recent_messages,
            chat_reportable: self.reportable.chat,
            visibility: self.status.visibility,
        };
        let id = self.id;
        let report_feed = feed.clone();
        draft_report_handled_if(
            &feed,
            false,
            ctx,
            move |report| report.is_reported_player(id),
            move |_| {
                ScreenAction::open(ReportPlayerScreen::new(
                    report_feed,
                    row,
                    chat_disabled_or_blocked,
                ))
            },
        )
    }

    /// A button pressed.
    fn press(&mut self, target: Target) -> Option<ScreenAction> {
        let friends = melon_net::friends::get();
        Some(match target {
            Target::ProfileName => ScreenAction::Clipboard(self.name.clone()),
            Target::Friend => {
                let friends = friends?;
                match self.friend_state {
                    FriendState::Friends => {
                        self.unfriend.set(false);
                        return Some(ScreenAction::open(RemovePopup::new(Rc::clone(
                            &self.unfriend,
                        ))));
                    }
                    FriendState::NotFriends => self.start(friends.send_friend_request_to(self.id)),
                    FriendState::RequestSent => {
                        self.start(friends.revoke_outgoing_friend_request(self.id));
                    }
                    FriendState::RequestReceived => {}
                }
                ScreenAction::None
            }
            Target::Accept => {
                self.start(friends?.accept_incoming_friend_request(self.id));
                ScreenAction::None
            }
            Target::Decline => {
                self.start(friends?.decline_incoming_friend_request(self.id));
                ScreenAction::None
            }
            Target::Mute => {
                self.mute_or_unmute();
                ScreenAction::None
            }
            Target::Report | Target::Done => return None,
        })
    }

    /// Whether `target` can be pressed (`isActive`).
    fn live(&self, target: Target) -> bool {
        match target {
            Target::Friend => self.buttons.friend_live(),
            Target::Accept => self.buttons.answer_live(true),
            Target::Decline => self.buttons.answer_live(false),
            Target::Report => self.reporting,
            Target::ProfileName | Target::Mute | Target::Done => true,
        }
    }

    fn profile_rects(&self) -> ProfileRects {
        let (x, y) = self.layout.profile;
        ProfileRects::of(x, y, self.name_w)
    }

    /// What is under `(x, y)`, pressable or not.
    fn target_at(&self, x: f32, y: f32) -> Option<Target> {
        let layout = &self.layout;
        let friend: &[(Rect, Target)] = match self.buttons {
            FriendButtons::Single { .. } => &[(layout.friend, Target::Friend)],
            FriendButtons::Incoming { .. } => &[
                (layout.accept, Target::Accept),
                (layout.decline, Target::Decline),
            ],
        };
        let rest = [
            (self.profile_rects().name, Target::ProfileName),
            (layout.mute, Target::Mute),
            (layout.report, Target::Report),
            (layout.done, Target::Done),
        ];
        friend
            .iter()
            .chain(&rest)
            .find(|(rect, _)| rect.contains(x, y))
            .map(|&(_, target)| target)
    }

    /// The tooltip `target` has now (`setTooltip`, `LOADING_TOOLTIP`).
    fn tooltip(&self, target: Target) -> Option<&'static str> {
        let (accept_loading, decline_loading) = match self.buttons {
            FriendButtons::Incoming {
                accept_loading,
                decline_loading,
                ..
            } => (accept_loading, decline_loading),
            FriendButtons::Single { .. } => (false, false),
        };
        Some(match target {
            Target::ProfileName => "chat.copy",
            Target::Friend => match self.buttons {
                FriendButtons::Single { loading: true, .. } => "gui.loading",
                _ => return None,
            },
            Target::Accept if accept_loading => "gui.loading",
            Target::Accept => "gui.friends.accept.tooltip",
            Target::Decline if decline_loading => "gui.loading",
            Target::Decline => "gui.friends.decline.tooltip",
            Target::Mute if self.hidden => "gui.player_options.unmute.tooltip",
            Target::Mute => "gui.player_options.mute.tooltip",
            Target::Report if !self.reporting => "gui.player_options.report.tooltip.disabled",
            Target::Report if self.has_draft => "gui.player_options.edit_report.tooltip",
            Target::Report => "gui.player_options.report.tooltip",
            Target::Done => return None,
        })
    }

    fn target_rect(&self, target: Target) -> Rect {
        let layout = &self.layout;
        match target {
            Target::ProfileName => self.profile_rects().name,
            Target::Friend => layout.friend,
            Target::Accept => layout.accept,
            Target::Decline => layout.decline,
            Target::Mute => layout.mute,
            Target::Report => layout.report,
            Target::Done => layout.done,
        }
    }

    /// The player's skin: the world's, else the menus' by id.
    fn skin(&self, ui: &Ui) -> SkinRef {
        let known = self
            .feed
            .as_ref()
            .and_then(|feed| feed.borrow().skins.get(&self.id).copied());
        known.unwrap_or_else(|| SkinRef {
            texture: crate::skin_cache::skin(self.id, ui.assets),
            slim: crate::skin_cache::slim(self.id),
        })
    }

    /// The friend buttons as they are.
    fn draw_friend_buttons(&self, ui: &mut Ui, hovered: Option<Target>) {
        let layout = self.layout;
        match self.buttons {
            FriendButtons::Single {
                label,
                active,
                loading,
            } => {
                let icon = (label == FriendLabel::CancelRequest)
                    .then_some((ui.assets.friends.cancel, REVOKE_ICON));
                let look = Look::of(active, hovered == Some(Target::Friend), loading);
                draw_button(ui, layout.friend, label.key(), look, icon);
            }
            FriendButtons::Incoming {
                active,
                accept_loading,
                decline_loading,
            } => {
                for (rect, target, key, loading) in [
                    (
                        layout.accept,
                        Target::Accept,
                        "gui.friends.accept",
                        accept_loading,
                    ),
                    (
                        layout.decline,
                        Target::Decline,
                        "gui.friends.decline",
                        decline_loading,
                    ),
                ] {
                    let lit = active && hovered == Some(target);
                    let sprites = match target {
                        Target::Accept => ui.assets.friends.accept,
                        _ => ui.assets.friends.reject,
                    };
                    let look = Look::of(active, lit, loading);
                    let icon = Some((sprites[usize::from(lit)], ANSWER_ICON));
                    draw_button(ui, rect, key, look, icon);
                }
            }
        }
    }
}

/// `friend_options`' screen out of what the friends overlay knows.
fn friend_screen(id: Uuid, name: String) -> crate::screen::FeedScreen {
    Box::new(move |feed| Box::new(PlayerOptionsScreen::for_friend(feed, id, &name)))
}

/// `FriendOptionsScreen`: a friend's Player Options, opened from the friends overlay.
#[must_use]
pub(crate) fn friend_options(id: Uuid, name: &str) -> ScreenAction {
    ScreenAction::OpenWithFeed(friend_screen(id, name.to_owned()))
}

/// A `LoadingButton`/`SpriteIconButton` as drawn: loading, its sprite and label, and
/// with `icon` (`TEXT_AND_ICON`) that after the label.
fn draw_button(
    ui: &mut Ui,
    rect: Rect,
    key: &'static str,
    look: Look,
    icon: Option<(GuiSprite, (f32, f32))>,
) {
    if look == Look::Loading {
        // `extractLoadingStateIfLoading`.
        ui.sprite(ui.assets.button_textures.disabled, rect);
        let loading = ui.assets.friends.loading;
        let x = rect.x + ((rect.w - 5.0) / 2.0).trunc();
        let y = rect.y + ((rect.h - 2.0) / 2.0).trunc();
        ui.sprite(loading, Rect::new(x, y, 5.0, 2.0));
        return;
    }
    let mut button = Button::new(key, rect.x, rect.y, rect.w, rect.h);
    button.enabled = look != Look::Inactive;
    button.hovered = look == Look::Hovered;
    button.draw(ui);
    if let Some((sprite, size)) = icon {
        let label_w = ui.text_width(ui.tr(key));
        ui.sprite(sprite, button.text_and_icon(label_w, size));
    }
}

impl Screen for PlayerOptionsScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let font = &ctx.assets.font;
        self.name_w = font.text_width(&self.name);
        let status_w = font.text_width(&self.status.text(ctx.lang).0);
        let profile_w = ProfileRects::width(self.name_w, status_w);
        self.layout = OptionsLayout::new(ctx.size(), profile_w);
    }

    /// The friends list's update listener, the presence (`applyPresenceUpdate`)
    /// and the actions' failures (`onActionFailed`).
    fn tick(&mut self) {
        let Some(friends) = melon_net::friends::get() else {
            return;
        };
        let mut refresh = false;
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
            refresh = true;
        }
        let updates = friends.updates();
        if updates != self.seen_updates {
            self.seen_updates = updates;
            refresh = true;
        }
        if refresh {
            self.refresh_state();
        }
        let presence = friends.presence_updates();
        if presence != self.seen_presence {
            self.seen_presence = presence;
            if self.status_from == StatusFrom::Presence {
                self.refresh_status(Some(&friends));
            }
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
    }

    fn cursor(&self) -> CursorKind {
        match self.target_at(self.mouse.0, self.mouse.1) {
            Some(target) if self.live(target) => CursorKind::Pointer,
            _ => CursorKind::Default,
        }
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let Some(target) = self.target_at(x, y).filter(|&target| self.live(target)) else {
            return ScreenAction::None;
        };
        ctx.click();
        match target {
            Target::Report => self.report(ctx),
            Target::Done => ScreenAction::Back,
            _ => self.press(target).unwrap_or(ScreenAction::None),
        }
    }

    fn on_text_event(&mut self, _event: TextEvent, _ctx: &ScreenContext) -> ScreenAction {
        ScreenAction::None
    }

    /// `added`: the draft may have come or gone, the popup may have answered.
    fn on_resume(&mut self, _ctx: &ScreenContext) {
        self.has_draft = context().has_draft_for(self.id);
        if self.unfriend.replace(false)
            && let Some(friends) = melon_net::friends::get()
        {
            self.running.push(friends.remove_friend(self.id));
        }
        self.refresh_state();
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        // `extractMenuBackground` and `extractListSeparators`.
        ui.list_background(LAYOUT.top(), LAYOUT.bottom(ui.height));
        let title = ui.tr("gui.player_options.title");
        ui.title(title, LAYOUT.title_y());
        let hovered = self.target_at(self.mouse.0, self.mouse.1);
        let skin = self.skin(ui);
        draw_flat_skin_scaled(ui, skin, self.layout.portrait, PORTRAIT_SCALE);
        draw_profile(
            ui,
            &self.profile_rects(),
            (self.id, &self.name),
            self.status,
            hovered == Some(Target::ProfileName),
        );
        self.draw_friend_buttons(ui, hovered);
        let mute = if self.hidden {
            "gui.player_options.unmute"
        } else {
            "gui.player_options.mute"
        };
        let lit = |target| hovered == Some(target);
        draw_button(
            ui,
            self.layout.mute,
            mute,
            Look::of(true, lit(Target::Mute), false),
            None,
        );
        let (report, icon) = if self.reporting && self.has_draft {
            (
                "gui.player_options.edit_report",
                Some((ui.assets.social.draft_report, DRAFT_ICON)),
            )
        } else {
            ("gui.player_options.report", None)
        };
        let look = Look::of(self.reporting, lit(Target::Report), false);
        draw_button(ui, self.layout.report, report, look, icon);
        let done = Look::of(true, lit(Target::Done), false);
        draw_button(ui, self.layout.done, "gui.done", done, None);
        if let Some(target) = hovered
            && let Some(key) = self.tooltip(target)
        {
            let text = ui.tr(key);
            ui.widget_tooltip(text, self.mouse, self.target_rect(target));
        }
    }
}
