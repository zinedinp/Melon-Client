//! `RealmsConfigureWorldScreen`: the realm's owner's screen, four tabs (worlds, players,
//! subscription, settings) over Play and Back.
//!
//! The realm, its regions, its subscription and its tier configuration are fetched on workers;
//! the tabs are loading tabs until all four answered (`onRealmsDataFetched`). What vanilla's
//! sub-screens call back into the screen (`saveSlotSettings`, `invitePlayer`, `stateChanged`,
//! …) arrives as [`Message`]s in the screen's [`Inbox`], read when it is the top again; a
//! flow that ends on `getNewScreen()` fires the screen's [`FlowDone`], and the screen fetches
//! everything again in place ([`RealmsConfigureWorldScreen::reset`]).

use std::sync::Arc;

use melon_base::gfx::TextureId;
use melon_protocol::component::Component;
use melon_services::realms::RealmsClient;
use melon_services::realms::dto::{
    PreferredRegionsDto, RealmTierConfigurationDto, RealmsServer, RealmsSlot, State, Subscription,
};

use super::super::common::confirm::RealmsConfirmScreen;
use super::super::common::error::RealmsGenericErrorScreen;
use super::super::common::screen::{confirm_link, draw_loading_dots};
use super::super::common::session::Realms;
use super::super::common::sprites::RealmsSprites;
use super::super::common::task::RealmsLongRunningMcoTaskScreen;
use super::super::common::text::{key_component, key_with};
use super::super::common::util::{Pending, supply_async};
use super::super::common::{FlowDone, Inbox, popup, texture};
use super::super::server_tasks::{close_server_task, open_server_task};
use super::super::{connect, hooks};
use super::invite::RealmsInviteScreen;
use super::invite_codes::RealmsInviteCodesScreen;
use super::model::{self, Message, SettingsSave};
use super::players::{self, PlayerAction, PlayersTab};
use super::region::RealmsPreferredRegionSelectionScreen;
use super::settings::{SaveCheck, SettingsAction, SettingsTab};
use super::slot_options::RealmsSlotOptionsScreen;
use super::subscription::{self, SubscriptionTab, extend_url};
use super::worlds::{self, SlotChoice, WorldsTab};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::StyledText;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::tab_bar::{self, TabBar};
use crate::widgets::{Rect, Ui};

/// The tabs' titles: `RealmsWorldsTab.TITLE`, `RealmsPlayersTab.TITLE`,
/// `RealmsSubscriptionTab.TITLE`, `RealmsSettingsTab.TITLE`.
const TAB_TITLES: [&str; 4] = [
    "mco.configure.worlds.title",
    "mco.configure.world.players.title",
    "mco.configure.world.subscription.tab",
    "mco.configure.world.settings.title",
];
const WORLDS: usize = 0;
const PLAYERS: usize = 1;
const SUBSCRIPTION: usize = 2;
const SETTINGS: usize = 3;
/// `FOOTER_SEPARATOR_HEIGHT`.
const FOOTER_SEPARATOR_HEIGHT: f32 = 2.0;
/// `LoadingTab`: the loading dots' widget and its 30 of bottom padding.
const LOADING_TAB_HEIGHT: f32 = super::super::common::screen::LOADING_DOTS_HEIGHT + 30.0;
/// `HeaderAndFooterLayout`'s footer under the tab bar.
const LAYOUT: HeaderFooter = HeaderFooter::new(tab_bar::HEIGHT, HeaderFooter::DEFAULT.footer);

/// The screen's widgets: the tabs' buttons, then the footer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Id {
    /// `RealmsWorldsTab.optionsButton`, `backupButton`, `resetWorldButton`.
    Options,
    Backup,
    ResetWorld,
    /// `RealmsPlayersTab`'s Invite Player and Invite Codes.
    Invite,
    InviteCodes,
    /// `RealmsSubscriptionTab`'s Extend and `deleteButton`.
    Extend,
    Delete,
    /// `playButton`, and Back.
    Play,
    Back,
}

/// Each tab's buttons.
const TAB_BUTTONS: [&[Id]; 4] = [
    &worlds::BUTTONS,
    &players::BUTTONS,
    &subscription::BUTTONS,
    &[],
];

/// The screen's widget set, as `init` and the tabs make it.
pub(super) fn widgets() -> WidgetSet<Id> {
    let button = |key: &'static str| Button::sized(key, BUTTON_W, BUTTON_H);
    let wide = |key: &'static str| Button::sized(key, WIDE_BUTTON_W, BUTTON_H);
    let mut play = button("mco.selectServer.play");
    play.textures = Some(RealmsSprites::realms_button);
    play.enabled = false;
    WidgetSet::new()
        .with_button(Id::Options, button("mco.configure.world.buttons.options"))
        .with_button(Id::Backup, button("mco.configure.world.backup"))
        .with_button(
            Id::ResetWorld,
            button("mco.configure.world.buttons.resetworld"),
        )
        .with_button(Id::Invite, button("mco.configure.world.buttons.invite"))
        .with_button(
            Id::InviteCodes,
            button("mco.configure.world.buttons.invite_codes"),
        )
        .with_button(Id::Extend, wide("mco.configure.world.subscription.extend"))
        .with_button(Id::Delete, wide("mco.configure.world.delete.button"))
        .with_button(Id::Play, play)
        .with_button(Id::Back, button("gui.back"))
}

/// The tabs once everything is fetched.
struct Tabs {
    worlds: WorldsTab,
    players: PlayersTab,
    subscription: SubscriptionTab,
    settings: SettingsTab,
}

/// What follows a settings save that worked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterSave {
    /// `onDeselected`.
    Nothing,
    /// `onClose`.
    Close,
    /// The play button: `onClose()` then `RealmsMainScreen.play`.
    Play,
    /// `if (save()) openTheWorld(false)`.
    OpenWorld,
    /// `if (save()) closeTheWorld()`.
    CloseWorld,
}

/// `saveSettings` on its worker.
struct SettingsCall {
    pending: Pending<()>,
    save: Box<SettingsSave>,
    previous: (i32, i32),
    after: AfterSave,
}

/// The four fetches of `init`.
#[derive(Default)]
struct Fetches {
    server: Option<Pending<RealmsServer>>,
    regions: Option<Pending<PreferredRegionsDto>>,
    subscription: Option<Pending<Subscription>>,
    tier: Option<Pending<RealmTierConfigurationDto>>,
}

/// `RealmsConfigureWorldScreen`.
pub struct RealmsConfigureWorldScreen {
    session: Arc<Realms>,
    /// `serverId`.
    server_id: i64,
    /// `serverData`, `regions`, `subscription`, `tierConfiguration`
    /// (`tierConfigurationFetched` once set).
    server: Option<RealmsServer>,
    regions: Option<PreferredRegionsDto>,
    subscription: Option<Subscription>,
    tier: Option<RealmTierConfigurationDto>,
    /// `stateChanged`: the main screen's list is refreshed on close.
    state_changed: bool,
    fetches: Fetches,
    /// `saveSlotSettings`' `updateSlot`.
    slot_save: Option<Pending<RealmsSlot>>,
    settings_save: Option<SettingsCall>,
    /// `RealmsSubscriptionTab.deleteRealm`.
    delete: Option<Pending<()>>,
    /// `tabNavigationBar`.
    tab_bar: TabBar,
    tabs: Option<Tabs>,
    widgets: WidgetSet<Id>,
    /// What the screens over this one leave it.
    inbox: Inbox<Message>,
    /// The flow over this screen that ends with `getNewScreen()`.
    flow: FlowDone,
    /// `OpenServerTask` or `CloseServerTask` runs over this screen: back without its
    /// answer (cancelled, failed), the realm is fetched again (`getNewScreen()`).
    task_pending: bool,
    /// The content changed in `poll`: lay it out again.
    dirty: bool,
    /// The tab area (`tabManager.setTabArea`).
    area: Rect,
    size: (f32, f32),
    mouse: (f32, f32),
}

impl RealmsConfigureWorldScreen {
    /// `new RealmsConfigureWorldScreen(lastScreen, serverId)`: everything fetched at once.
    #[must_use]
    pub fn new(session: Arc<Realms>, server_id: i64) -> Self {
        let mut screen = Self {
            session,
            server_id,
            server: None,
            regions: None,
            subscription: None,
            tier: None,
            state_changed: false,
            fetches: Fetches::default(),
            slot_save: None,
            settings_save: None,
            delete: None,
            tab_bar: TabBar::new(&TAB_TITLES),
            tabs: None,
            widgets: widgets(),
            inbox: Inbox::new(),
            flow: FlowDone::new(),
            task_pending: false,
            dirty: false,
            area: Rect::new(0.0, 0.0, 0.0, 0.0),
            size: (0.0, 0.0),
            mouse: (-1.0, -1.0),
        };
        screen.reset(None);
        screen
    }

    /// `getNewScreen()` (`known` empty) and `getNewScreenWithKnownData(serverData)`: the
    /// screen as new, keeping `stateChanged`; what isn't known fetched again (`init`).
    fn reset(&mut self, known: Option<RealmsServer>) {
        if known.is_none() {
            self.regions = None;
        }
        self.server = known;
        self.subscription = None;
        self.tier = None;
        self.tabs = None;
        self.slot_save = None;
        self.settings_save = None;
        self.delete = None;
        self.fetches = Fetches::default();
        // `init`: four loading tabs, the settings one inactive, the first selected.
        self.tab_bar = TabBar::new(&TAB_TITLES);
        self.tab_bar.set_active(SETTINGS, false);
        self.widgets.set_enabled(Id::Play, false);
        self.update_visibility();
        let client = self.session.client();
        let id = self.server_id;
        if self.server.is_none() {
            self.fetches.server = Some(supply_async(&client, "Couldn't get own world", move |c| {
                c.get_own_realm(id)
            }));
        }
        if self.regions.is_none() {
            self.fetches.regions = Some(supply_async(
                &client,
                "Couldn't get realms region data",
                RealmsClient::get_preferred_region_selections,
            ));
        }
        self.fetches.subscription = Some(supply_async(
            &client,
            "Couldn't get subscription",
            move |c| c.subscription_for(id),
        ));
        self.fetches.tier = Some(supply_async(
            &client,
            "Couldn't get Realm tier configuration",
            move |c| c.get_realm_tier_configuration(id),
        ));
        self.dirty = true;
        self.on_data_fetched();
    }

    /// `onRealmsDataFetched`: once the realm, its regions, its subscription and its tier are
    /// in, the real tabs in place of the loading ones, the selected tab kept.
    fn on_data_fetched(&mut self) {
        let (Some(server), Some(regions), Some(subscription), Some(tier)) = (
            self.server.as_mut(),
            self.regions.as_ref(),
            self.subscription.as_ref(),
            self.tier.as_ref(),
        ) else {
            return;
        };
        let qualities = model::region_service_quality(regions);
        let snapshot = self.session.snapshot();
        let worlds = WorldsTab::new(server, &mut self.widgets);
        let players = PlayersTab::new(server);
        let subscription = SubscriptionTab::new(server, subscription, snapshot, &mut self.widgets);
        let settings = SettingsTab::new(server, Some(tier), qualities);
        self.tabs = Some(Tabs {
            worlds,
            players,
            subscription,
            settings,
        });
        self.tab_bar.set_active(SETTINGS, !server.expired);
        self.update_buttons();
        self.update_visibility();
        self.dirty = true;
    }

    /// `updateButtonStates`.
    fn update_buttons(&mut self) {
        if let Some(server) = &self.server {
            let active = server.should_play_button_be_active(self.session.local_player());
            self.widgets.set_enabled(Id::Play, active);
        }
    }

    /// The selected tab's buttons shown, the others' hidden; none while loading.
    fn update_visibility(&mut self) {
        let selected = self.tab_bar.selected();
        let loaded = self.tabs.is_some();
        for (tab, ids) in TAB_BUTTONS.iter().enumerate() {
            for &id in *ids {
                self.widgets.set_visible(id, loaded && tab == selected);
            }
        }
    }

    /// `stateChanged()`: every tab's `updateData`.
    fn state_changed(&mut self) {
        self.state_changed = true;
        let snapshot = self.session.snapshot();
        if let (Some(server), Some(tabs)) = (self.server.as_mut(), self.tabs.as_mut()) {
            tabs.worlds.update_data(server, &mut self.widgets);
            tabs.players.update_data(server);
            tabs.subscription
                .update_data(server, snapshot, &mut self.widgets);
            tabs.settings.update_data(server);
        }
        self.dirty = true;
    }

    /// `TabManager.setCurrentTab`: `onDeselected` (the settings saved) and `onSelected` (the
    /// worlds and settings tabs' `updateData`).
    fn select_tab(&mut self, tab: usize) -> ScreenAction {
        let previous = self.tab_bar.selected();
        if tab == previous {
            return ScreenAction::None;
        }
        let action = if previous == SETTINGS {
            self.save_settings(AfterSave::Nothing)
        } else {
            ScreenAction::None
        };
        self.tab_bar.select(tab);
        if let (Some(server), Some(tabs)) = (self.server.as_mut(), self.tabs.as_mut()) {
            match tab {
                WORLDS => tabs.worlds.update_data(server, &mut self.widgets),
                SETTINGS => tabs.settings.update_data(server),
                _ => {}
            }
        }
        self.update_visibility();
        self.dirty = true;
        action
    }

    /// `RealmsSettingsTab.save()` with what follows it once it worked.
    fn save_settings(&mut self, after: AfterSave) -> ScreenAction {
        let (Some(server), Some(tabs)) = (self.server.as_ref(), self.tabs.as_mut()) else {
            return self.after_save(after);
        };
        match tabs.settings.save(server) {
            SaveCheck::Saved => self.after_save(after),
            SaveCheck::Send { save, previous } => {
                let call = save.clone();
                let pending =
                    supply_async(&self.session.client(), "Couldn't save settings", move |c| {
                        call.send(c)
                    });
                self.settings_save = Some(SettingsCall {
                    pending,
                    save,
                    previous,
                    after,
                });
                ScreenAction::None
            }
        }
    }

    fn after_save(&mut self, after: AfterSave) -> ScreenAction {
        match after {
            AfterSave::Nothing => ScreenAction::None,
            AfterSave::Close => self.finish_close(),
            AfterSave::Play => self.play(),
            AfterSave::OpenWorld => self.server_task(true),
            AfterSave::CloseWorld => self.server_task(false),
        }
    }

    /// `onClose`: the settings tab saved first when it is the current one.
    fn close(&mut self) -> ScreenAction {
        if self.tabs.is_some() && self.tab_bar.selected() == SETTINGS {
            self.save_settings(AfterSave::Close)
        } else {
            self.finish_close()
        }
    }

    /// `setScreen(lastScreen)`, and `lastScreen.resetScreen()` after a change.
    fn finish_close(&self) -> ScreenAction {
        if self.state_changed {
            self.session.refresh_server_list();
        }
        ScreenAction::Back
    }

    /// The play button: `onClose()`, then `RealmsMainScreen.play(serverData, this)` over the
    /// main screen.
    fn play(&self) -> ScreenAction {
        let back = self.finish_close();
        let Some(server) = &self.server else {
            return back;
        };
        match connect::play(&self.session, server, false) {
            ScreenAction::Open(screen) => ScreenAction::Replace(screen),
            _ => back,
        }
    }

    /// `openTheWorld(false)` / `closeTheWorld()`: `OpenServerTask` or `CloseServerTask`; done,
    /// the screen with the realm's new state (`getNewScreenWithKnownData`).
    fn server_task(&mut self, open: bool) -> ScreenAction {
        let client = self.session.client();
        let (task, state) = if open {
            (open_server_task(client, self.server_id), State::Open)
        } else {
            (close_server_task(client, self.server_id), State::Closed)
        };
        let inbox = self.inbox.clone();
        self.task_pending = true;
        self.leave(ScreenAction::open(RealmsLongRunningMcoTaskScreen::new(
            vec![task],
            move |()| {
                inbox.send(Message::ServerState(state));
                ScreenAction::Back
            },
        )))
    }

    /// A new flow for a hook: its end fetches everything again.
    fn new_flow(&mut self) -> FlowDone {
        self.flow = FlowDone::new();
        self.flow.clone()
    }

    /// Another screen goes on top: no hover left behind for its tooltips.
    fn leave(&mut self, action: ScreenAction) -> ScreenAction {
        if matches!(action, ScreenAction::Open(_) | ScreenAction::Replace(_)) {
            self.mouse = (-1.0, -1.0);
            self.widgets.hover(-1.0, -1.0);
            self.tab_bar.on_mouse_move(-1.0, -1.0);
        }
        action
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        let action = match id {
            Id::Back => self.close(),
            Id::Play => {
                if self.tabs.is_some() && self.tab_bar.selected() == SETTINGS {
                    self.save_settings(AfterSave::Play)
                } else {
                    self.play()
                }
            }
            _ => self.press_tab_button(id),
        };
        self.leave(action)
    }

    /// The tabs' buttons.
    fn press_tab_button(&mut self, id: Id) -> ScreenAction {
        let Some(server) = &self.server else {
            return ScreenAction::None;
        };
        let session = Arc::clone(&self.session);
        match id {
            Id::Options => ScreenAction::open(RealmsSlotOptionsScreen::new(
                self.inbox.clone(),
                server.slot(server.active_slot).copy(),
                server.world_type,
                server.active_slot,
            )),
            Id::Backup => {
                let (server, slot) = (server.copy(), server.active_slot);
                ScreenAction::Open(hooks::backups(session, server, slot, self.new_flow()))
            }
            // `resetButtonPressed`.
            Id::ResetWorld => {
                let minigame = server.is_minigame_active();
                let server = if minigame {
                    server.clone()
                } else {
                    server.copy()
                };
                let flow = self.new_flow();
                ScreenAction::Open(if minigame {
                    hooks::switch_to_minigame(session, server, flow)
                } else {
                    hooks::reset_world_for_slot(session, server, flow)
                })
            }
            Id::Invite => ScreenAction::open(RealmsInviteScreen::new(
                session.client(),
                server,
                self.inbox.clone(),
            )),
            Id::InviteCodes => {
                ScreenAction::open(RealmsInviteCodesScreen::new(session.client(), server.id))
            }
            Id::Extend => ScreenAction::open(confirm_link(extend_url(
                server.remote_subscription_id.as_deref(),
                session.local_player(),
            ))),
            Id::Delete => {
                let inbox = self.inbox.clone();
                ScreenAction::open(popup::warning(
                    "mco.configure.world.delete.question.line1",
                    move |_| {
                        inbox.send(Message::DeleteRealm);
                        ScreenAction::Back
                    },
                ))
            }
            Id::Play | Id::Back => ScreenAction::None,
        }
    }

    /// A slot button: `RealmsWorldSlotButton`'s action.
    fn press_slot(&mut self, choice: SlotChoice) -> ScreenAction {
        let Some(server) = self.server.clone() else {
            return ScreenAction::None;
        };
        let session = Arc::clone(&self.session);
        let inbox = self.inbox.clone();
        let flow = self.new_flow();
        let question = "mco.configure.world.slot.switch.question.line1";
        match choice {
            SlotChoice::Minigame => {
                ScreenAction::Open(hooks::switch_to_minigame(session, server, flow))
            }
            // `switchToEmptySlot`.
            SlotChoice::EmptySlot(slot) => ScreenAction::open(popup::info(question, move |_| {
                inbox.send(Message::StateChanged);
                ScreenAction::Replace(hooks::reset_world_for_empty_slot(
                    Arc::clone(&session),
                    server.clone(),
                    slot,
                    flow.clone(),
                ))
            })),
            // `switchToFullSlot`: the task's screen goes back to `getNewScreen()` whatever
            // it ends with.
            SlotChoice::FullSlot(slot) => ScreenAction::open(popup::info(question, move |_| {
                inbox.send(Message::StateChanged);
                inbox.send(Message::Refetch);
                ScreenAction::Replace(hooks::switch_slot(
                    Arc::clone(&session),
                    server.id,
                    slot,
                    flow.clone(),
                ))
            })),
        }
    }

    /// A player row's button.
    fn press_player(&mut self, action: PlayerAction) -> ScreenAction {
        let (Some(server), Some(tabs)) = (self.server.as_ref(), self.tabs.as_mut()) else {
            return ScreenAction::None;
        };
        let client = self.session.client();
        match action {
            PlayerAction::Op(index) => {
                tabs.players.set_operator(&client, server, index, true);
                ScreenAction::None
            }
            PlayerAction::Deop(index) => {
                tabs.players.set_operator(&client, server, index, false);
                ScreenAction::None
            }
            // `uninvite(index)`.
            PlayerAction::Remove(index) => {
                let Some(player) = server.players.get(index) else {
                    return ScreenAction::None;
                };
                let (name, uuid) = (player.name.clone(), player.uuid);
                let inbox = self.inbox.clone();
                ScreenAction::open(RealmsConfirmScreen::new(
                    key_component("mco.question"),
                    key_with(
                        "mco.configure.world.uninvite.player",
                        vec![Component::text(name)],
                    ),
                    move |yes, _| {
                        if yes {
                            inbox.send(Message::Uninvite {
                                index,
                                player: uuid,
                            });
                        }
                        ScreenAction::Back
                    },
                ))
            }
        }
    }

    /// The settings tab's buttons.
    fn settings_action(&mut self, action: SettingsAction) -> ScreenAction {
        let (Some(server), Some(tabs)) = (self.server.as_ref(), self.tabs.as_ref()) else {
            return ScreenAction::None;
        };
        let action = match action {
            // `openPreferenceSelector`.
            SettingsAction::SelectRegion => {
                ScreenAction::open(RealmsPreferredRegionSelectionScreen::new(
                    self.inbox.clone(),
                    tabs.settings.qualities().to_vec(),
                    tabs.settings.selection(),
                ))
            }
            SettingsAction::CloseOpen if server.state == State::Open => {
                let inbox = self.inbox.clone();
                ScreenAction::open(popup::custom(
                    "mco.configure.world.close.question.title",
                    "mco.configure.world.close.question.line1",
                    move |_| {
                        inbox.send(Message::CloseWorld);
                        ScreenAction::Back
                    },
                ))
            }
            SettingsAction::CloseOpen => self.save_settings(AfterSave::OpenWorld),
        };
        self.leave(action)
    }

    /// The messages the screens over this one left.
    fn read_inbox(&mut self) -> ScreenAction {
        // Taken first: a message may start a new task (the close popup's Continue).
        let back_from_task = std::mem::take(&mut self.task_pending);
        let mut action = ScreenAction::None;
        let mut refetch = false;
        let mut known = None;
        for message in self.inbox.take() {
            let next = self.on_message(message, &mut refetch, &mut known);
            if !matches!(next, ScreenAction::None) {
                action = next;
            }
        }
        if back_from_task && known.is_none() {
            refetch = true;
        }
        if self.flow.is_done() {
            self.flow = FlowDone::new();
            self.state_changed = true;
            refetch = true;
        }
        if refetch {
            self.reset(None);
        } else if let Some(server) = known {
            self.reset(Some(server));
        }
        action
    }

    fn on_message(
        &mut self,
        message: Message,
        refetch: &mut bool,
        known: &mut Option<RealmsServer>,
    ) -> ScreenAction {
        match message {
            Message::StateChanged => self.state_changed(),
            Message::Refetch => *refetch = true,
            // `invitePlayer`.
            Message::Players(players) => {
                if let Some(server) = &mut self.server {
                    server.players = players;
                }
                self.state_changed();
            }
            Message::SaveSlot(slot) => return self.save_slot(slot),
            // `PlayerEntry.uninvite`'s yes: the call left to run, the row gone at once.
            Message::Uninvite { index, player } => {
                if let Some(server) = &mut self.server
                    && super::players::remove_player(&mut server.players, index, player)
                {
                    let id = server.id;
                    drop(supply_async(
                        &self.session.client(),
                        "Couldn't uninvite user",
                        move |c| c.uninvite(id, player),
                    ));
                    if let Some(tabs) = &mut self.tabs {
                        tabs.players.update_data(server);
                    }
                    self.dirty = true;
                }
            }
            Message::DeleteRealm => {
                let id = self.server_id;
                self.delete = Some(supply_async(
                    &self.session.client(),
                    "Couldn't delete world",
                    move |c| c.delete_realm(id),
                ));
            }
            Message::CloseWorld => return self.save_settings(AfterSave::CloseWorld),
            Message::Region(selection) => {
                if let Some(tabs) = &mut self.tabs {
                    tabs.settings.apply_region(selection);
                }
            }
            Message::ServerState(state) => {
                if let Some(mut server) = self.server.take() {
                    server.state = state;
                    self.state_changed = true;
                    *known = Some(server);
                }
            }
        }
        ScreenAction::None
    }

    /// `saveSlotSettings(slot)`: refused for another slot, else `updateSlot` on a worker.
    fn save_slot(&mut self, slot: RealmsSlot) -> ScreenAction {
        let Some(server) = &self.server else {
            return ScreenAction::None;
        };
        match model::prepare_slot(server, slot) {
            Err(error) => {
                melon_base::warn!("Couldn't save slot settings: {error}");
                self.leave(ScreenAction::open(RealmsGenericErrorScreen::service(
                    &error,
                )))
            }
            Ok(slot) => {
                let id = server.id;
                self.slot_save = Some(supply_async(
                    &self.session.client(),
                    "Couldn't save slot settings",
                    move |c| {
                        c.update_slot(id, slot.slot_id, &slot.options, &slot.settings)
                            .map(|()| slot)
                    },
                ));
                ScreenAction::None
            }
        }
    }

    /// The fetches' answers: an error goes over the main screen (`createErrorScreen`).
    fn poll_fetches(&mut self) -> Option<ScreenAction> {
        let fetches = &mut self.fetches;
        let mut arrived = false;
        let mut failed = None;
        if let Some(answer) = fetches.server.as_mut().and_then(Pending::poll) {
            fetches.server = None;
            match answer {
                Ok(server) => {
                    self.server = Some(server);
                    arrived = true;
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(answer) = fetches.regions.as_mut().and_then(Pending::poll) {
            fetches.regions = None;
            match answer {
                Ok(regions) => {
                    self.regions = Some(regions);
                    arrived = true;
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(answer) = fetches.subscription.as_mut().and_then(Pending::poll) {
            fetches.subscription = None;
            match answer {
                Ok(subscription) => {
                    self.subscription = Some(subscription);
                    arrived = true;
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(answer) = fetches.tier.as_mut().and_then(Pending::poll) {
            fetches.tier = None;
            match answer {
                Ok(tier) => {
                    self.tier = Some(tier);
                    arrived = true;
                }
                Err(error) => failed = Some(error),
            }
        }
        if let Some(error) = failed {
            self.fetches = Fetches::default();
            return Some(ScreenAction::Replace(Box::new(
                RealmsGenericErrorScreen::service(&error),
            )));
        }
        if arrived {
            self.on_data_fetched();
        }
        None
    }

    /// The saves' and the deletion's answers.
    fn poll_calls(&mut self) -> ScreenAction {
        if let Some(answer) = self.slot_save.as_mut().and_then(Pending::poll) {
            self.slot_save = None;
            match answer {
                Ok(slot) => {
                    if let Some(server) = &mut self.server
                        && model::apply_slot(server, slot)
                    {
                        self.session.refresh_server_list();
                    }
                    self.state_changed();
                }
                Err(error) => {
                    return self.leave(ScreenAction::open(RealmsGenericErrorScreen::service(
                        &error,
                    )));
                }
            }
        }
        if let Some(answer) = self
            .settings_save
            .as_mut()
            .and_then(|call| call.pending.poll())
            && let Some(call) = self.settings_save.take()
        {
            match answer {
                Ok(()) => {
                    if let Some(server) = &mut self.server {
                        call.save.apply(server);
                    }
                    self.state_changed();
                    return self.after_save(call.after);
                }
                Err(error) => {
                    if let Some(tabs) = &mut self.tabs {
                        tabs.settings.restore_distances(call.previous);
                    }
                    let screen = Box::new(RealmsGenericErrorScreen::service(&error));
                    // `onClose` goes to the main screen whatever the save did.
                    return self.leave(if call.after == AfterSave::Close {
                        ScreenAction::Replace(screen)
                    } else {
                        ScreenAction::Open(screen)
                    });
                }
            }
        }
        if let Some(answer) = self.delete.as_mut().and_then(Pending::poll) {
            self.delete = None;
            return match answer {
                // `setScreen(configurationScreen.getLastScreen())`.
                Ok(()) => ScreenAction::Back,
                Err(error) => {
                    ScreenAction::Replace(Box::new(RealmsGenericErrorScreen::service(&error)))
                }
            };
        }
        ScreenAction::None
    }

    /// A save runs: the screen waits for it.
    fn busy(&self) -> bool {
        self.settings_save.is_some()
    }
}

impl Screen for RealmsConfigureWorldScreen {
    /// `init` / `repositionElements`: the tab bar, the tab area between it and the footer,
    /// Play and Back in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.size = (width, height);
        self.dirty = false;
        self.tab_bar.resize(width);
        let top = LAYOUT.top();
        self.area = Rect::new(0.0, top, width, LAYOUT.bottom(height) - top);
        self.widgets.centered_row(
            &[Id::Play, Id::Back],
            width,
            LAYOUT.footer_button_y(height),
            SPACING,
        );
        let area = self.area;
        if let Some(tabs) = &mut self.tabs {
            tabs.worlds.layout(area, &mut self.widgets);
            tabs.players.layout(ctx, area, &mut self.widgets);
            tabs.subscription.layout(ctx, area, &mut self.widgets);
            tabs.settings.layout(area);
        }
        self.update_visibility();
    }

    fn poll(&mut self) -> ScreenAction {
        let action = self.read_inbox();
        if !matches!(action, ScreenAction::None) {
            return action;
        }
        if let Some(action) = self.poll_fetches() {
            return action;
        }
        if let (Some(server), Some(tabs)) = (self.server.as_mut(), self.tabs.as_mut())
            && tabs.players.poll(server)
        {
            self.dirty = true;
        }
        let action = self.poll_calls();
        if !matches!(action, ScreenAction::None) {
            return action;
        }
        if std::mem::take(&mut self.dirty) {
            return ScreenAction::Rebuild;
        }
        ScreenAction::None
    }

    fn on_resume(&mut self, _ctx: &ScreenContext) {
        self.dirty = true;
    }

    fn upload_images(&mut self, upload: &mut dyn FnMut(&image::RgbaImage) -> Option<TextureId>) {
        texture::upload_pending(upload);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.tab_bar.on_mouse_move(x, y);
        self.widgets.hover(x, y);
        if let Some(tabs) = &mut self.tabs {
            match self.tab_bar.selected() {
                PLAYERS => tabs.players.on_mouse_move(x, y),
                SETTINGS => tabs.settings.on_mouse_move(x, y),
                _ => {}
            }
        }
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        if let Some(tabs) = &mut self.tabs {
            match self.tab_bar.selected() {
                PLAYERS => tabs.players.on_mouse_up(),
                SETTINGS => tabs.settings.on_mouse_up(),
                _ => {}
            }
        }
    }

    fn on_scroll(&mut self, delta: f32) {
        if let Some(tabs) = &mut self.tabs {
            match self.tab_bar.selected() {
                PLAYERS => tabs.players.on_scroll(delta),
                SETTINGS => tabs.settings.on_scroll(delta),
                _ => {}
            }
        }
    }

    fn cursor(&self) -> CursorKind {
        if self.tab_bar.hovered() {
            return CursorKind::Pointer;
        }
        let tab = self
            .tabs
            .as_ref()
            .and_then(|tabs| match self.tab_bar.selected() {
                WORLDS => tabs
                    .worlds
                    .hovers_slot(self.mouse.0, self.mouse.1)
                    .then_some(CursorKind::Pointer),
                PLAYERS => self
                    .server
                    .as_ref()
                    .and_then(|server| tabs.players.cursor(server)),
                SETTINGS => tabs.settings.cursor(),
                _ => None,
            });
        self.widgets.cursor().or(tab).unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.busy() {
            return ScreenAction::None;
        }
        if let Some(tab) = self.tab_bar.on_click(x, y) {
            if tab != self.tab_bar.selected() {
                ctx.click();
            }
            return self.select_tab(tab);
        }
        if let Some(id) = self.widgets.click(x, y) {
            if let Some(tabs) = &mut self.tabs {
                tabs.settings.blur();
            }
            return self.press(id, ctx);
        }
        let selected = self.tab_bar.selected();
        let Some(tabs) = &mut self.tabs else {
            return ScreenAction::None;
        };
        match selected {
            WORLDS => match tabs.worlds.click(x, y) {
                Some(choice) => {
                    ctx.click();
                    let action = self.press_slot(choice);
                    self.leave(action)
                }
                None => ScreenAction::None,
            },
            PLAYERS => {
                let Some(server) = &self.server else {
                    return ScreenAction::None;
                };
                match tabs.players.click(x, y, server) {
                    Some(action) => {
                        ctx.click();
                        let action = self.press_player(action);
                        self.leave(action)
                    }
                    None => ScreenAction::None,
                }
            }
            SETTINGS => match tabs.settings.click(x, y, ctx) {
                Some(action) => self.settings_action(action),
                None => ScreenAction::None,
            },
            _ => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        if self.busy() {
            return ScreenAction::None;
        }
        if self.tab_bar.selected() == SETTINGS
            && let Some(tabs) = &mut self.tabs
            && let Some(action) = tabs.settings.key(&event, ctx)
        {
            return match action {
                Some(action) => self.settings_action(action),
                None => ScreenAction::None,
            };
        }
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => self.press(id, ctx),
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        if self.busy() {
            return Some(ScreenAction::None);
        }
        Some(self.close())
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        let (width, height) = self.size;
        // `extractMenuBackground`: the tab header's background, the menu's under it.
        crate::background::push_menu_overlay_rect(
            ui.draw_list,
            ui.assets.white,
            0.0,
            LAYOUT.top(),
            ui.width,
            ui.height - LAYOUT.top(),
        );
        self.tab_bar.draw(ui);
        let separator = ui.assets.footer_separator;
        let separator_y = height - LAYOUT.footer - FOOTER_SEPARATOR_HEIGHT;
        ui.draw_list.push_rect_tiled_x(
            separator,
            [0.0, separator_y, width, FOOTER_SEPARATOR_HEIGHT],
            32.0,
            [1.0; 4],
        );
        let area = self.area;
        if let (Some(tabs), Some(server)) = (&self.tabs, &self.server) {
            match self.tab_bar.selected() {
                WORLDS => tabs.worlds.draw(ui, ctx, self.mouse),
                PLAYERS => tabs.players.draw(ui, server),
                SUBSCRIPTION => tabs.subscription.draw(ui),
                _ => tabs.settings.draw(ui),
            }
        } else {
            // `LoadingTab`: the loading dots centred in the tab area, 30 over its bottom.
            let title =
                StyledText::from_component(&key_component("mco.configure.world.loading"), ui.lang);
            let top = area.y + ((area.h - LOADING_TAB_HEIGHT) / 2.0).trunc();
            draw_loading_dots(ui, &title, area.x + (area.w / 2.0).floor(), top);
        }
        self.widgets.draw(ui);
        // The tooltips: the closed realm's play button, the expired realm's settings tab.
        let mouse = self.mouse;
        if let Some((Id::Play, rect)) = self.widgets.at(mouse.0, mouse.1)
            && let Some(server) = &self.server
            && !self.widgets.button(Id::Play).enabled
            && server.state == State::Closed
        {
            let text = ui.tr("mco.play.button.realm.closed");
            ui.widget_tooltip(text, mouse, rect);
        }
        if self.server.as_ref().is_some_and(|server| server.expired)
            && self.tabs.is_some()
            && self.tab_bar.tab_under(mouse.0, mouse.1) == Some(SETTINGS)
        {
            let text = ui.tr("mco.configure.world.settings.expired");
            ui.widget_tooltip(text, mouse, self.tab_bar.tab_rect(SETTINGS));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_selected_tab_shows_its_buttons() {
        let realms = super::super::super::common::session::testing::realms();
        let mut screen = RealmsConfigureWorldScreen::new(realms, 1);
        let visible = |screen: &RealmsConfigureWorldScreen, id| screen.widgets.is_visible(id);
        assert!(!visible(&screen, Id::Options), "loading");
        assert!(!screen.tab_bar.is_active(SETTINGS));
        assert!(!screen.widgets.button(Id::Play).enabled);

        screen.server = Some(super::super::model::tests::server());
        screen.regions = Some(PreferredRegionsDto::default());
        screen.subscription = Some(Subscription::parse("{}"));
        screen.tier = Some(RealmTierConfigurationDto::default());
        screen.on_data_fetched();
        assert!(screen.tabs.is_some());
        assert!(screen.tab_bar.is_active(SETTINGS));
        assert!(visible(&screen, Id::Options));
        assert!(!visible(&screen, Id::Invite));

        assert!(matches!(screen.select_tab(PLAYERS), ScreenAction::None));
        assert!(!visible(&screen, Id::Options));
        assert!(visible(&screen, Id::Invite) && visible(&screen, Id::InviteCodes));
        screen.select_tab(SUBSCRIPTION);
        assert!(visible(&screen, Id::Extend) && visible(&screen, Id::Delete));
        screen.select_tab(SETTINGS);
        assert!(
            TAB_BUTTONS[SUBSCRIPTION]
                .iter()
                .all(|&id| !visible(&screen, id))
        );
        // Nothing changed in the settings: leaving them sends nothing.
        screen.select_tab(WORLDS);
        assert!(screen.settings_save.is_none());
    }

    #[test]
    fn messages_refetch_or_keep_the_realm() {
        let realms = super::super::super::common::session::testing::realms();
        let mut screen = RealmsConfigureWorldScreen::new(realms, 1);
        screen.server = Some(super::super::model::tests::server());
        screen.regions = Some(PreferredRegionsDto::default());
        screen.subscription = Some(Subscription::parse("{}"));
        screen.tier = Some(RealmTierConfigurationDto::default());
        screen.on_data_fetched();

        screen.inbox.send(Message::Players(Vec::new()));
        assert!(matches!(screen.read_inbox(), ScreenAction::None));
        assert!(screen.state_changed);
        assert!(screen.tabs.is_some(), "no refetch");
        assert!(screen.server.as_ref().is_some_and(|s| s.players.is_empty()));

        // An open task that came back without an answer: everything again.
        screen.task_pending = true;
        let _ = screen.read_inbox();
        assert!(screen.tabs.is_none() && screen.server.is_none());
        assert!(screen.fetches.server.is_some());

        // The task's answer keeps the realm and its regions.
        screen.server = Some(super::super::model::tests::server());
        screen.regions = Some(PreferredRegionsDto::default());
        screen.task_pending = true;
        screen.inbox.send(Message::ServerState(State::Open));
        let _ = screen.read_inbox();
        assert_eq!(screen.server.as_ref().map(|s| s.state), Some(State::Open));
        assert!(screen.regions.is_some());
        assert!(screen.fetches.server.is_none() && screen.fetches.subscription.is_some());

        // The close popup's Continue: nothing to save, the close task starts at once.
        let mut server = super::super::model::tests::server();
        server.name = Some("Realm".into());
        screen.server = Some(server);
        screen.subscription = Some(Subscription::parse("{}"));
        screen.tier = Some(RealmTierConfigurationDto::default());
        screen.on_data_fetched();
        screen.inbox.send(Message::CloseWorld);
        assert!(matches!(screen.read_inbox(), ScreenAction::Open(_)));
        assert!(screen.task_pending && screen.tabs.is_some());

        // A finished flow fetches again too.
        screen.flow.finish();
        let _ = screen.read_inbox();
        assert!(screen.server.is_none());
        assert!(!screen.flow.is_done());
    }
}
