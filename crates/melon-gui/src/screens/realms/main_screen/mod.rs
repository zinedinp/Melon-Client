//! `RealmsMainScreen`: the player's realms, the realms they can make, a link notification; the
//! Realms header over them and Play, Configure, Renew, Leave, Add Realm and Back under them.
//!
//! [`model`] holds what isn't drawing (rows, selection, button states, links), [`draw`] the
//! rows. Data comes from the session's `RealmsDataFetcher` subscriptions once the availability
//! check passed; a change to it rebuilds the screen through [`ScreenAction::Rebuild`], since
//! wrapping the notification's text needs the font.

pub mod draw;
pub mod model;

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use melon_services::realms::dto::{
    PingResult, RealmsNews, RealmsNotification, RealmsServer, RealmsServerPlayerLists,
};
use melon_services::realms::{
    AvailabilityResult, RealmsClient, RealmsMessage, ServerListData, Subscribed,
};
use miraculix::cast::Cast;
use uuid::Uuid;

use self::draw::{RowContext, RowTooltip, draw_entry};
use self::model::{
    ButtonStates, Entry, LayoutState, NOTIFICATION_HEIGHT_WITHOUT_TEXT, NotificationLayout,
    build_entries, button_states, extend_realms_url, first_info_popup, layout_state,
    notification_text_width, notifications_to_mark, owned_non_expired_ids, restore_selection,
};
use super::availability;
use super::common::error::RealmsGenericErrorScreen;
use super::common::header::{HeaderButton, RealmsHeader};
use super::common::list::{RowClick, RowList, content};
use super::common::popup::{self, PopupBuilder, PopupScreen};
use super::common::screen::{
    COLOR_WHITE, LOADING_DOTS_HEIGHT, confirm_link, draw_loading_dots, rgb,
};
use super::common::session::{self, Realms};
use super::common::sprites::RealmsSprites;
use super::common::text::{RealmsText, key_component};
use super::common::util::{Pending, spawn_named, supply_async};
use super::common::{FlowDone, Inbox};
use super::connect;
use super::create_realm::RealmsCreateRealmScreen;
use super::hooks;
use super::join_code::RealmsJoinRealmWithCodeScreen;
use super::pdp::{self, RealmsPdpScreen};
use super::pending_invites::RealmsPendingInvitesScreen;
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::{self, StyledText};
use crate::widgets::button::{Button, TexturesFn};
use crate::widgets::layout::BUTTON_H;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `RealmsMainScreen.BUTTON_WIDTH`, `BUTTON_COLUMNS`, `BUTTON_SPACING`, `CONTENT_WIDTH`,
/// `HEADER_HEIGHT`, `FOOTER_PADDING`.
const BUTTON_WIDTH: f32 = 100.0;
const BUTTON_COLUMNS: usize = 3;
const BUTTON_SPACING: f32 = 4.0;
const CONTENT_WIDTH: f32 = 308.0;
const HEADER_HEIGHT: f32 = 44.0;
const FOOTER_PADDING: f32 = 11.0;
/// `RealmSelectionList`'s row width and default row height.
const ROW_WIDTH: f32 = 300.0;
const ROW_HEIGHT: f32 = 36.0;
/// `createNoRealmsContent`: the picture, the spacing, the text's padding
/// (`FocusableTextWidget.DEFAULT_PADDING`).
const NO_REALMS_IMAGE_W: f32 = 130.0;
const NO_REALMS_IMAGE_H: f32 = 64.0;
const NO_REALMS_SPACING: f32 = 8.0;
const TEXT_PADDING: f32 = 4.0;

/// `RealmsMainScreen.regionsPinged`: the regions are pinged once a game.
static REGIONS_PINGED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Play,
    Configure,
    Renew,
    Leave,
    AddRealm,
    Back,
}

/// `dataSubscription`.
struct Subscriptions {
    servers: Subscribed<ServerListData>,
    invites: Subscribed<usize>,
    trial: Subscribed<bool>,
    online: Subscribed<RealmsServerPlayerLists>,
    news: Subscribed<RealmsNews>,
}

/// A call the screen made and waits on.
enum Call {
    /// `markNotificationsAsSeen`.
    Seen(Vec<Uuid>, Pending<()>),
    /// `dismissNotification`.
    Dismiss(Uuid, Pending<()>),
    /// `leaveServer`.
    Leave(Pending<()>),
}

/// The notification row's text and link button, laid out with the font.
struct NotificationView {
    lines: Vec<StyledText>,
    button: Button,
}

/// `RealmsMainScreen`.
pub struct RealmsMainScreen {
    session: Arc<Realms>,
    /// `availability`, until its answer.
    availability: Option<Pending<AvailabilityResult>>,
    subscriptions: Option<Subscriptions>,
    /// `callRealmsClient(RealmsClient::getNotifications, …)`.
    notifications_call: Option<Pending<Vec<RealmsNotification>>>,
    calls: Vec<Call>,
    /// `serverList`, sorted (`RealmsServerList.updateServersList`); `None` until the first.
    servers: Option<Vec<RealmsServer>>,
    snapshot_servers: Vec<RealmsServer>,
    online: Arc<RealmsServerPlayerLists>,
    notifications: Vec<RealmsNotification>,
    /// `handledSeenNotifications`, and those being marked.
    handled_seen: HashSet<Uuid>,
    /// The notifications callback's `InfoPopup`.
    popup: InfoPopupStep,
    /// `redirectToPdpIfNoRealms`.
    redirect: bool,
    trial_available: bool,
    state: LayoutState,
    header: RealmsHeader,
    widgets: WidgetSet<Id>,
    buttons: ButtonStates,
    list: RowList,
    entries: Vec<Entry>,
    notification: Option<NotificationView>,
    /// The layout's text.
    loading_text: StyledText,
    no_realms: Vec<StyledText>,
    footer_h: f32,
    size: (f32, f32),
    mouse: (f32, f32),
    /// Popups' Continue and OK, read back here.
    leave_requests: Inbox<i64>,
    dismiss_requests: Inbox<Uuid>,
    /// The join-with-code flow: `resetScreen` when it fires.
    joined: FlowDone,
    /// The data changed: lay out again.
    dirty: bool,
    version: String,
}

/// Where the notifications callback's `InfoPopup` is: picking it needs the language (at the
/// next layout), opening it a poll.
enum InfoPopupStep {
    Idle,
    /// Notifications came in: pick one at the next layout.
    Pick,
    /// Open this at the next poll.
    Open(Box<PopupScreen>),
}

impl RealmsMainScreen {
    /// `new RealmsMainScreen(lastScreen)` for the account's session, or the invalid session
    /// error without one. `from_title`: opened from the title screen, which sends a player with
    /// no realms on to the PDP screen (`redirectToPdpIfNoRealms`).
    #[must_use]
    pub fn open(ctx: &ScreenContext, from_title: bool) -> Box<dyn Screen> {
        match session::session(ctx) {
            Some(session) => Box::new(Self::with_session(session, from_title)),
            None => Box::new(RealmsGenericErrorScreen::new(
                "mco.error.invalid.session.title",
                "mco.error.invalid.session.message",
            )),
        }
    }

    /// `new RealmsMainScreen(lastScreen)` over `session`; `redirect` as in [`Self::open`].
    #[must_use]
    pub fn with_session(session: Arc<Realms>, redirect: bool) -> Self {
        let availability = Some(session.check_availability());
        let version = session.client().version().name.clone();
        Self {
            session,
            availability,
            subscriptions: None,
            notifications_call: None,
            calls: Vec::new(),
            servers: None,
            snapshot_servers: Vec::new(),
            online: Arc::default(),
            notifications: Vec::new(),
            handled_seen: HashSet::new(),
            popup: InfoPopupStep::Idle,
            redirect,
            trial_available: false,
            state: LayoutState::Loading,
            header: RealmsHeader::new(),
            widgets: Self::buttons(),
            buttons: ButtonStates::default(),
            list: RowList::new(ROW_WIDTH, ROW_HEIGHT),
            entries: Vec::new(),
            notification: None,
            loading_text: StyledText::default(),
            no_realms: Vec::new(),
            footer_h: 0.0,
            size: (0.0, 0.0),
            mouse: (0.0, 0.0),
            leave_requests: Inbox::new(),
            dismiss_requests: Inbox::new(),
            joined: FlowDone::new(),
            dirty: false,
            version,
        }
    }

    /// `init`'s buttons, 100 wide.
    fn buttons() -> WidgetSet<Id> {
        let button = |label: &'static str| Button::sized(label, BUTTON_WIDTH, BUTTON_H);
        WidgetSet::new()
            .with_button(Id::Play, button("mco.selectServer.play"))
            .with_button(Id::Configure, button("mco.selectServer.configure"))
            .with_button(Id::Renew, button("mco.selectServer.expiredRenew"))
            .with_button(Id::Leave, button("mco.selectServer.leave"))
            .with_button(Id::AddRealm, button("mco.selectServer.purchase"))
            .with_button(Id::Back, button("gui.back"))
    }

    /// `getSelectedServer()`.
    fn selected_server(&self) -> Option<&RealmsServer> {
        self.list
            .selected()
            .and_then(|index| self.entries.get(index))
            .and_then(Entry::server)
    }

    /// `updateButtonStates`.
    fn update_buttons(&mut self) {
        let states = button_states(
            self.selected_server(),
            self.session.local_player(),
            self.state,
        );
        self.buttons = states;
        for (id, on) in [
            (Id::Play, states.play),
            (Id::Configure, states.configure),
            (Id::Renew, states.renew),
            (Id::Leave, states.leave),
            (Id::AddRealm, states.add_realm),
        ] {
            self.widgets.set_enabled(id, on);
        }
        self.header.set_join_active(states.add_realm);
    }

    /// `createLayout(state)`'s footer: a grid of 3 columns, 4 apart; Play, Configure, Renew,
    /// Leave only for the list. Its height, `footer.getHeight() + 22`.
    fn layout_footer(&mut self, width: f32, height: f32) {
        let list = self.state == LayoutState::List;
        for id in [Id::Play, Id::Configure, Id::Renew, Id::Leave] {
            self.widgets.set_visible(id, list);
        }
        let ids: &[Id] = if list {
            &[
                Id::Play,
                Id::Configure,
                Id::Renew,
                Id::Leave,
                Id::AddRealm,
                Id::Back,
            ]
        } else {
            &[Id::AddRealm, Id::Back]
        };
        let rows = ids.len().div_ceil(BUTTON_COLUMNS);
        let columns = ids.len().min(BUTTON_COLUMNS);
        let grid_w = columns.nearest_as::<f32>() * (BUTTON_WIDTH + BUTTON_SPACING) - BUTTON_SPACING;
        let grid_h = rows.nearest_as::<f32>() * (BUTTON_H + BUTTON_SPACING) - BUTTON_SPACING;
        self.footer_h = grid_h + 2.0 * FOOTER_PADDING;
        let left = ((width - grid_w) / 2.0).floor();
        let top = height - self.footer_h + FOOTER_PADDING;
        for (i, id) in ids.iter().enumerate() {
            let column = (i % BUTTON_COLUMNS).nearest_as::<f32>();
            let row = (i / BUTTON_COLUMNS).nearest_as::<f32>();
            self.widgets.set_position(
                *id,
                left + column * (BUTTON_WIDTH + BUTTON_SPACING),
                top + row * (BUTTON_H + BUTTON_SPACING),
            );
        }
    }

    /// `refreshListAndLayout`: the rows again (the selection kept), their heights, the state.
    fn refresh_entries(&mut self, ctx: &ScreenContext) {
        let previous = self
            .list
            .selected()
            .and_then(|index| self.entries.get(index))
            .and_then(Entry::key);
        let servers = self.servers.as_deref().unwrap_or_default();
        let (entries, shown) = build_entries(
            &self.notifications,
            &self.snapshot_servers,
            servers,
            self.session.snapshot(),
        );
        self.state = layout_state(
            self.servers.is_some(),
            servers.len(),
            self.snapshot_servers.len(),
            self.notifications.len(),
        );
        if let Some(uuid) = shown {
            let ids = notifications_to_mark(
                self.notifications
                    .iter()
                    .filter(|notification| notification.uuid == uuid),
                &self.handled_seen,
            );
            self.mark_seen(ids);
        }
        self.entries = entries;
        self.notification = self.entries.iter().find_map(|entry| match entry {
            Entry::Notification {
                message, button, ..
            } => {
                let message = RealmsText::from(message.clone()).styled(ctx.lang);
                let lines = text::wrap(
                    &ctx.assets.font,
                    &message,
                    notification_text_width(ROW_WIDTH),
                );
                let label = RealmsText::from(button.clone()).plain(ctx.lang);
                Some(NotificationView {
                    lines,
                    button: Button::sized(label, 150.0, BUTTON_H),
                })
            }
            _ => None,
        });
        let notification_h = self
            .notification
            .as_ref()
            .map_or(0.0, |view| view.lines.len().nearest_as::<f32>() * 9.0);
        self.list.set_heights(
            self.entries
                .iter()
                .map(|entry| match entry {
                    Entry::Notification { .. } => NOTIFICATION_HEIGHT_WITHOUT_TEXT + notification_h,
                    _ => ROW_HEIGHT,
                })
                .collect(),
        );
        self.list
            .select(restore_selection(&self.entries, previous.as_ref()));
    }

    /// `markNotificationsAsSeen`, for the ids [`notifications_to_mark`] picked.
    fn mark_seen(&mut self, ids: Vec<Uuid>) {
        if ids.is_empty() {
            return;
        }
        self.handled_seen.extend(ids.iter().copied());
        let sent = ids.clone();
        let call = supply_async(
            &self.session.client(),
            "Failed to execute call to Realms Service",
            move |client| client.notifications_seen(&sent),
        );
        self.calls.push(Call::Seen(ids, call));
    }

    /// The notifications callback's popup: the first `InfoPopup` the language can title, its
    /// buttons dismissing it.
    fn info_popup(&mut self, ctx: &ScreenContext) -> Option<PopupScreen> {
        let (notification, info) = first_info_popup(&self.notifications, |key| ctx.lang.has(key))?;
        let uuid = notification.uuid;
        let dismiss = self.dismiss_requests.clone();
        let mut builder = PopupBuilder::new(info.title.component())
            .image(info.image.clone())
            .message(info.message.component_or(RealmsMessage::literal("")));
        if let Some(button) = &info.url_button {
            let label = RealmsText::from(button.url_text.component_or(
                RealmsMessage::translatable(melon_services::realms::dto::BUTTON_TEXT_FALLBACK_KEY),
            ))
            .plain(ctx.lang);
            let url = button.url.clone();
            let dismiss = dismiss.clone();
            builder = builder.button(label, move |_| {
                dismiss.send(uuid);
                ScreenAction::Replace(Box::new(confirm_link(url.clone())))
            });
        }
        let popup = builder
            .close_button("gui.ok")
            .on_close(move || dismiss.send(uuid))
            .build();
        let ids = notifications_to_mark([notification], &self.handled_seen);
        self.mark_seen(ids);
        Some(popup)
    }

    /// `play(getSelectedServer(), this)`.
    fn play(&self) -> ScreenAction {
        match self.selected_server() {
            Some(server) => connect::play(&self.session, server, false),
            None => ScreenAction::None,
        }
    }

    /// `ServerEntry.createUninitializedRealm`.
    fn create_realm(&self, server: &RealmsServer) -> ScreenAction {
        ScreenAction::open(RealmsCreateRealmScreen::new(
            Arc::clone(&self.session),
            server.clone(),
            server.is_snapshot_realm(),
        ))
    }

    /// `AvailableSnapshotEntry.addSnapshotRealm`: the popup asking to make a snapshot realm.
    fn offer_snapshot_realm(&self, parent: &RealmsServer) -> ScreenAction {
        let session = Arc::clone(&self.session);
        let parent = parent.clone();
        ScreenAction::open(
            PopupBuilder::new("mco.snapshot.createSnapshotPopup.title")
                .message("mco.snapshot.createSnapshotPopup.text")
                .button("mco.selectServer.create", move |_| {
                    ScreenAction::Replace(Box::new(RealmsCreateRealmScreen::new(
                        Arc::clone(&session),
                        parent.clone(),
                        true,
                    )))
                })
                .close_button("gui.cancel")
                .build(),
        )
    }

    /// A row clicked (`mouseClicked`) or chosen with Enter (`keyPressed`); `double` for a
    /// second click, which plays.
    fn activate(
        &self,
        index: usize,
        double: bool,
        enter: bool,
        ctx: &ScreenContext,
    ) -> ScreenAction {
        let local = self.session.local_player();
        match self.entries.get(index) {
            Some(Entry::Server(server))
                if server.state == melon_services::realms::dto::State::Uninitialized =>
            {
                ctx.click();
                self.create_realm(server)
            }
            Some(Entry::Server(server))
                if (double || enter) && server.should_play_button_be_active(local) =>
            {
                ctx.click();
                connect::play(&self.session, server, false)
            }
            Some(Entry::AvailableSnapshot(parent)) => {
                ctx.click();
                self.offer_snapshot_realm(parent)
            }
            _ => ScreenAction::None,
        }
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        let local = self.session.local_player();
        match id {
            Id::Play => self.play(),
            // `configureClicked`.
            Id::Configure => match self.selected_server() {
                Some(server) if server.owner_uuid == local => {
                    ScreenAction::Open(hooks::configure_world(Arc::clone(&self.session), server.id))
                }
                _ => ScreenAction::None,
            },
            // `onRenew`.
            Id::Renew => match self.selected_server() {
                Some(server) => ScreenAction::open(confirm_link(extend_realms_url(
                    server.remote_subscription_id.as_deref(),
                    local,
                    server.expired_trial,
                ))),
                None => ScreenAction::None,
            },
            // `leaveClicked`.
            Id::Leave => match self.selected_server() {
                Some(server) if server.owner_uuid != local => {
                    let id = server.id;
                    let requests = self.leave_requests.clone();
                    ScreenAction::open(popup::info(
                        key_component("mco.configure.world.leave.question.line1"),
                        move |_| {
                            requests.send(id);
                            ScreenAction::Back
                        },
                    ))
                }
                _ => ScreenAction::None,
            },
            // `openRealmsPdp`.
            Id::AddRealm => ScreenAction::open(RealmsPdpScreen::new(
                Arc::clone(&self.session),
                self.trial_available,
                false,
            )),
            Id::Back => ScreenAction::Back,
        }
    }

    fn press_header(&mut self, button: HeaderButton, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match button {
            // `openJoinRealmScreen`.
            HeaderButton::JoinRealm => {
                self.joined = FlowDone::new();
                ScreenAction::open(RealmsJoinRealmWithCodeScreen::new(
                    Arc::clone(&self.session),
                    self.joined.clone(),
                ))
            }
            HeaderButton::PendingInvites => {
                ScreenAction::open(RealmsPendingInvitesScreen::new(Arc::clone(&self.session)))
            }
            HeaderButton::News => pdp::open_news(&self.session, &mut self.header),
        }
    }

    /// The availability's answer: its error screen in place of this one, or the data
    /// subscribed to (`initDataFetcher`) and the notifications fetched.
    fn on_availability(&mut self, result: &AvailabilityResult) -> ScreenAction {
        if let Some(screen) =
            availability::error_screen(result, &self.version, self.session.snapshot())
        {
            return ScreenAction::Replace(screen);
        }
        let fetcher = self.session.fetcher();
        self.subscriptions = Some(Subscriptions {
            servers: fetcher.server_list_update_task.subscribe(),
            invites: fetcher.pending_invites_task.subscribe(),
            trial: fetcher.trial_availability_task.subscribe(),
            online: fetcher.online_players_task.subscribe(),
            news: fetcher.news_task.subscribe(),
        });
        drop(fetcher);
        self.notifications_call = Some(supply_async(
            &self.session.client(),
            "Failed to execute call to Realms Service",
            RealmsClient::get_notifications,
        ));
        ScreenAction::None
    }

    /// The server list's subscription: sorted, the PDP screen instead when there are none and
    /// this came from the title screen, the regions pinged once for an owner.
    fn on_servers(&mut self, data: &ServerListData) -> ScreenAction {
        let mut servers = data.server_list.clone();
        let player = self.session.player_name().to_owned();
        servers.sort_by(|a, b| RealmsServer::mco_compare(a, b, &player));
        let local = self.session.local_player();
        let owned = owned_non_expired_ids(&servers, local);
        self.servers = Some(servers);
        self.snapshot_servers
            .clone_from(&data.available_snapshot_servers);
        self.dirty = true;
        if !owned.is_empty() && !REGIONS_PINGED.swap(true, Ordering::Relaxed) {
            self.ping_regions(owned);
        }
        // `openPdpIfNoRealms`.
        if self.redirect {
            self.redirect = false;
            if data.server_list.is_empty() && data.available_snapshot_servers.is_empty() {
                return ScreenAction::Replace(Box::new(RealmsPdpScreen::new(
                    Arc::clone(&self.session),
                    self.trial_available,
                    true,
                )));
            }
        }
        ScreenAction::None
    }

    /// `pingRegions`: off the GUI thread, failures logged.
    fn ping_regions(&self, realm_ids: Vec<i64>) {
        let client = self.session.client();
        drop(spawn_named("Realms region ping", move || {
            let ping_results = melon_services::realms::ping::ping_all_regions();
            let result = PingResult {
                ping_results,
                realm_ids,
            };
            if let Err(error) = client.send_ping_results(&result) {
                melon_base::warn!("Could not send ping result to Realms: {error}");
            }
            Ok(())
        }));
    }

    /// The calls' answers.
    fn poll_calls(&mut self) -> ScreenAction {
        let mut action = ScreenAction::None;
        let mut index = 0;
        while index < self.calls.len() {
            let answer = match &mut self.calls[index] {
                Call::Seen(_, pending) | Call::Dismiss(_, pending) | Call::Leave(pending) => {
                    pending.poll()
                }
            };
            let Some(answer) = answer else {
                index += 1;
                continue;
            };
            match (self.calls.swap_remove(index), answer) {
                (Call::Seen(ids, _), Err(_)) => {
                    // Marked again next time.
                    for id in ids {
                        self.handled_seen.remove(&id);
                    }
                }
                (Call::Seen(..), Ok(())) | (Call::Dismiss(_, _), Err(_)) => {}
                (Call::Dismiss(uuid, _), Ok(())) => {
                    self.notifications.retain(|notification| {
                        !(notification.dismissable && notification.uuid == uuid)
                    });
                    self.dirty = true;
                }
                (Call::Leave(_), Ok(())) => self.session.refresh_server_list(),
                (Call::Leave(_), Err(error)) => {
                    melon_base::warn!("Couldn't configure world: {error}");
                    action = ScreenAction::open(RealmsGenericErrorScreen::service(&error));
                }
            }
        }
        action
    }

    /// What the popups asked for: realms to leave, notifications to dismiss.
    fn take_requests(&mut self) {
        for id in self.leave_requests.take() {
            let client = self.session.client();
            self.calls
                .push(Call::Leave(spawn_named("Realms-leave-server", move || {
                    client.uninvite_myself_from(id)
                })));
        }
        for uuid in self.dismiss_requests.take() {
            let dismissing = self
                .calls
                .iter()
                .any(|call| matches!(call, Call::Dismiss(id, _) if *id == uuid));
            if dismissing {
                continue;
            }
            let call = supply_async(
                &self.session.client(),
                "Failed to execute call to Realms Service",
                move |client| client.notifications_dismiss(&[uuid]),
            );
            self.calls.push(Call::Dismiss(uuid, call));
        }
    }

    /// The notification row's link button where the row is now.
    fn place_notification(&mut self) {
        let Some(index) = self
            .entries
            .iter()
            .position(|entry| matches!(entry, Entry::Notification { .. }))
        else {
            return;
        };
        let rect = content(self.list.row_rect(index));
        let Some(view) = &mut self.notification else {
            return;
        };
        let message_h = view.lines.len().nearest_as::<f32>() * 9.0;
        let layout = NotificationLayout::new(rect, ROW_WIDTH, message_h);
        view.button.x = layout.button.x;
        view.button.y = layout.button.y;
        let (x, y) = self.mouse;
        let over_list = self.list.row_at(x, y).is_some();
        view.button.hovered = over_list && layout.button.contains(x, y);
    }

    /// A click on the notification row's cross or link button.
    fn click_notification(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> Option<ScreenAction> {
        let index = self.list.row_at(x, y)?;
        let Some(Entry::Notification {
            uuid,
            url,
            dismissable,
            ..
        }) = self.entries.get(index)
        else {
            return None;
        };
        let view = self.notification.as_ref()?;
        let message_h = view.lines.len().nearest_as::<f32>() * 9.0;
        let layout =
            NotificationLayout::new(content(self.list.row_rect(index)), ROW_WIDTH, message_h);
        if *dismissable && layout.cross.contains(x, y) {
            ctx.click();
            self.dismiss_requests.send(*uuid);
            return Some(ScreenAction::None);
        }
        if layout.button.contains(x, y) {
            ctx.click();
            return Some(ScreenAction::open(confirm_link(url.clone())));
        }
        None
    }
}

impl Screen for RealmsMainScreen {
    /// `init` and `repositionElements`; also `refreshListAndLayout` and `rebuildWidgets` when
    /// the data changed.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.size = (width, height);
        self.dirty = false;
        // `createPlayButton`, `createAddRealmButton`: the `RealmsButton` is Play without a trial,
        // Free Trial with one.
        let realms_button: TexturesFn = RealmsSprites::realms_button;
        self.widgets.button_mut(Id::Play).textures =
            (!self.trial_available).then_some(realms_button);
        let add_realm = self.widgets.button_mut(Id::AddRealm);
        add_realm.textures = self.trial_available.then_some(realms_button);
        add_realm.label = if self.trial_available {
            "mco.selectServer.freeTrial".into()
        } else {
            "mco.selectServer.purchase".into()
        };

        let join_w = ctx
            .assets
            .font
            .text_width(ctx.lang.get("mco.selectServer.joinRealm"));
        self.header
            .layout(width, HEADER_HEIGHT, BUTTON_SPACING, join_w);
        self.refresh_entries(ctx);
        self.layout_footer(width, height);
        self.list
            .set_bounds(HEADER_HEIGHT, height - self.footer_h, width);
        self.loading_text =
            StyledText::from_component(&key_component("mco.selectServer.loading"), ctx.lang);
        self.no_realms = text::wrap(
            &ctx.assets.font,
            &StyledText::from_component(&key_component("mco.selectServer.noRealms"), ctx.lang),
            CONTENT_WIDTH - 2.0 * TEXT_PADDING,
        );
        self.update_buttons();
        self.place_notification();
        if matches!(self.popup, InfoPopupStep::Pick) {
            self.popup = self.info_popup(ctx).map_or(InfoPopupStep::Idle, |popup| {
                InfoPopupStep::Open(Box::new(popup))
            });
        }
    }

    /// `tick`: the availability, the subscriptions, the calls and the popups' requests.
    fn poll(&mut self) -> ScreenAction {
        if self.joined.is_done() {
            // `resetScreen`.
            self.joined = FlowDone::new();
            self.list.select(None);
            self.session.refresh_server_list();
            self.update_buttons();
        }
        if let Some(answer) = self.availability.as_mut().and_then(Pending::poll) {
            self.availability = None;
            let result = answer.unwrap_or_else(AvailabilityResult::unexpected);
            let action = self.on_availability(&result);
            if !matches!(action, ScreenAction::None) {
                return action;
            }
        }
        if let InfoPopupStep::Open(popup) = std::mem::replace(&mut self.popup, InfoPopupStep::Idle)
        {
            return ScreenAction::Open(popup);
        }
        self.take_requests();
        let action = self.poll_calls();
        if !matches!(action, ScreenAction::None) {
            return action;
        }
        if let Some(answer) = self.notifications_call.as_mut().and_then(Pending::poll) {
            self.notifications_call = None;
            if let Ok(notifications) = answer {
                self.notifications = notifications;
                self.popup = InfoPopupStep::Pick;
                self.dirty = true;
            }
        }
        if let Some(subscriptions) = &mut self.subscriptions {
            let servers = subscriptions.servers.poll();
            if let Some(count) = subscriptions.invites.poll() {
                self.header.set_pending_invites(*count);
            }
            // `setTrialAvailable`.
            if let Some(trial) = subscriptions.trial.poll()
                && *trial != self.trial_available
            {
                self.trial_available = *trial;
                self.dirty = true;
            }
            if let Some(online) = subscriptions.online.poll() {
                self.online = online;
            }
            if let Some(news) = subscriptions.news.poll() {
                let mut fetcher = self.session.fetcher();
                fetcher.news_manager.update_unread_news(&news);
                let link = fetcher.news_manager.news_link().map(str::to_owned);
                let unread = fetcher.news_manager.has_unread_news();
                drop(fetcher);
                self.header.set_news(link, unread);
            }
            if let Some(servers) = servers {
                let action = self.on_servers(&servers);
                if !matches!(action, ScreenAction::None) {
                    return action;
                }
            }
        }
        if self.dirty {
            return ScreenAction::Rebuild;
        }
        ScreenAction::None
    }

    fn on_resume(&mut self, ctx: &ScreenContext) {
        if self.dirty || matches!(self.popup, InfoPopupStep::Pick) {
            self.resize(ctx);
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.header.hover(x, y);
        self.widgets.hover(x, y);
        self.list.on_mouse_move(x, y);
        self.place_notification();
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        if self.state == LayoutState::List {
            self.list.on_scroll(delta);
            self.place_notification();
        }
    }

    fn cursor(&self) -> CursorKind {
        self.header
            .cursor()
            .or_else(|| self.widgets.cursor())
            .or_else(|| {
                (self.state == LayoutState::List)
                    .then(|| self.list.cursor())
                    .flatten()
            })
            .unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(button) = self.header.click(x, y) {
            return self.press_header(button, ctx);
        }
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        if self.state != LayoutState::List {
            return ScreenAction::None;
        }
        if let Some(action) = self.click_notification(x, y, ctx) {
            return action;
        }
        match self.list.on_click(x, y) {
            RowClick::Row { index, double } => {
                self.list.select(Some(index));
                self.update_buttons();
                self.activate(index, double, false, ctx)
            }
            RowClick::None | RowClick::Scrollbar => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if let Some(button) = self.header.key(&event) {
            return self.press_header(button, ctx);
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => return self.press(id, ctx),
            KeyResult::Taken | KeyResult::Edited(_) => return ScreenAction::None,
            KeyResult::Ignored => {}
        }
        if self.state != LayoutState::List {
            return ScreenAction::None;
        }
        match event {
            TextEvent::Up | TextEvent::Down => {
                let delta = if matches!(event, TextEvent::Up) {
                    -1
                } else {
                    1
                };
                if self.list.move_selection(delta, |_| true) {
                    self.update_buttons();
                    self.place_notification();
                }
                ScreenAction::None
            }
            TextEvent::Enter => match self.list.selected() {
                Some(index) => self.activate(index, false, true, ctx),
                None => ScreenAction::None,
            },
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        let (width, height) = self.size;
        ui.menu_background();
        let content_top = HEADER_HEIGHT;
        let content_h = height - self.footer_h - content_top;
        let mut tooltip = None;
        match self.state {
            LayoutState::Loading => {
                let top = content_top + ((content_h - LOADING_DOTS_HEIGHT) / 2.0).floor();
                draw_loading_dots(ui, &self.loading_text, (width / 2.0).floor(), top);
            }
            LayoutState::NoRealms => {
                let text_h = self.no_realms.len().nearest_as::<f32>() * 9.0 + 2.0 * TEXT_PADDING;
                let total = NO_REALMS_IMAGE_H + NO_REALMS_SPACING + text_h;
                let top = content_top + ((content_h - total) / 2.0).floor();
                ui.sprite(
                    ui.assets.realms.no_realms,
                    Rect::new(
                        ((width - NO_REALMS_IMAGE_W) / 2.0).floor(),
                        top,
                        NO_REALMS_IMAGE_W,
                        NO_REALMS_IMAGE_H,
                    ),
                );
                let x = ((width - CONTENT_WIDTH) / 2.0).floor() + TEXT_PADDING;
                let mut y = top + NO_REALMS_IMAGE_H + NO_REALMS_SPACING + TEXT_PADDING;
                for line in &self.no_realms {
                    ui.styled(line, x, y, [1.0; 3]);
                    y += 9.0;
                }
            }
            LayoutState::List => {
                let row = RowContext {
                    local_player: self.session.local_player(),
                    snapshot: self.session.snapshot(),
                    online: &self.online,
                    mouse: self.mouse,
                    over_list: self.list.row_at(self.mouse.0, self.mouse.1).is_some(),
                    notification_lines: self
                        .notification
                        .as_ref()
                        .map_or(&[], |view| view.lines.as_slice()),
                    row_width: ROW_WIDTH,
                };
                self.list.draw(
                    ui,
                    |_| true,
                    |ui, index, rect, hovered| {
                        if let Some(entry) = self.entries.get(index) {
                            let asked = draw_entry(ui, entry, rect, hovered, &row);
                            tooltip = tooltip.take().or(asked);
                            if let (Entry::Notification { .. }, Some(view)) =
                                (entry, &self.notification)
                            {
                                view.button.draw(ui);
                            }
                        }
                    },
                );
            }
        }
        self.header.draw(ui);
        self.widgets.draw(ui);
        if self.session.snapshot() {
            ui.text(
                &format!("Minecraft {}", self.version),
                2.0,
                height - 10.0,
                rgb(COLOR_WHITE),
            );
        }
        match tooltip {
            Some(RowTooltip::Mouse(lines)) => ui.mouse_tooltip(&lines, self.mouse),
            Some(RowTooltip::Widget(text, rect)) => {
                ui.widget_tooltip_styled(&text, self.mouse, rect);
            }
            None => {}
        }
        // The play button's `RealmsServer.WORLD_CLOSED_COMPONENT`.
        let play = self.widgets.button(Id::Play);
        let play_rect = Rect::new(play.x, play.y, play.w, play.h);
        if self.state == LayoutState::List
            && self.buttons.play_closed_tooltip
            && play_rect.contains(self.mouse.0, self.mouse.1)
        {
            let text = ui.tr("mco.play.button.realm.closed");
            ui.widget_tooltip(text, self.mouse, play_rect);
        }
    }
}
