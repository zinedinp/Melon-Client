//! Where the main flow hands over to the screens the later parts port: the Configure World
//! screen (`configure/`), and the reset world and broken world screens (`world/`).
//!
//! Each hook takes what vanilla's constructor takes, Melon-style: the session in place of
//! `RealmsClient.getOrCreate()`, the screen below in place of `lastScreen` (the hook's screen
//! is opened on top of it), and a [`FlowDone`] where vanilla runs a callback that returns to
//! an earlier screen. Until those screens exist each hook opens a placeholder.

use std::sync::Arc;

use melon_services::realms::dto::RealmsServer;

use super::common::FlowDone;
use super::common::session::Realms;
use super::create_realm::RealmCreationTask;
use crate::screen::Screen;
use crate::screens::menu::placeholder::placeholder_screen;

/// `new RealmsConfigureWorldScreen(mainScreen, serverId)`: the Configure World screen of realm
/// `server_id`, over the main screen (`RealmsMainScreen.configureClicked`, `OpenServerTask`'s
/// "configure" ending).
///
/// The main screen refreshes its list when it is the top again; the configure screen calls
/// [`Realms::refresh_server_list`] after a change, as vanilla's `RealmsMainScreen.refreshServerList`.
#[must_use]
pub fn configure_world(session: Arc<Realms>, server_id: i64) -> Box<dyn Screen> {
    let _ = (session, server_id);
    Box::new(placeholder_screen("mco.configure.world.title"))
}

/// `RealmsResetWorldScreen.forNewRealm(lastScreen, serverData, realmCreationTask,
/// resetWorldRunnable)`: the world of a realm being created (`RealmsCreateRealmScreen`'s
/// Create, and a click on an uninitialized realm), from which `RealmsCreateWorldFlow` makes or
/// uploads one. `creation` names the realm first (run it before the world task:
/// [`RealmCreationTask::task`]); `done` is `resetWorldRunnable` (the server list refreshed,
/// back to the main screen): fire it and each screen of the flow goes back.
#[must_use]
pub fn reset_world_for_new_realm(
    session: Arc<Realms>,
    server: RealmsServer,
    creation: RealmCreationTask,
    done: FlowDone,
) -> Box<dyn Screen> {
    let _ = (session, server, creation, done);
    Box::new(placeholder_screen("mco.selectServer.create"))
}

/// `new RealmsBrokenWorldScreen(lastScreen, serverId, isMinigame)`: a world that needs a reset
/// or a backup (`GetServerDetailsTask` on error 6006 for the realm's owner).
#[must_use]
pub fn broken_world(session: Arc<Realms>, server_id: i64, is_minigame: bool) -> Box<dyn Screen> {
    let _ = (session, server_id, is_minigame);
    Box::new(placeholder_screen("mco.brokenworld.title"))
}

/// `RealmsResetWorldScreen.forEmptySlot(configurationScreen, slot, serverData,
/// resetWorldRunnable)`: a new world in the empty slot `slot` (`RealmsWorldsTab.switchToEmptySlot`).
/// `done` is `resetWorldRunnable`: fire it to go back to the Configure World screen, which then
/// fetches the realm again (vanilla's `configurationScreen.getNewScreen()`).
#[must_use]
pub fn reset_world_for_empty_slot(
    session: Arc<Realms>,
    server: RealmsServer,
    slot: i32,
    done: FlowDone,
) -> Box<dyn Screen> {
    let _ = (session, server, slot, done);
    Box::new(placeholder_screen("mco.configure.world.switch.slot"))
}

/// `RealmsResetWorldScreen.forResetSlot(configurationScreen, serverData, resetWorldRunnable)`:
/// the active slot's world reset (`RealmsWorldsTab`'s Reset World button). `done` as in
/// [`reset_world_for_empty_slot`].
#[must_use]
pub fn reset_world_for_slot(
    session: Arc<Realms>,
    server: RealmsServer,
    done: FlowDone,
) -> Box<dyn Screen> {
    let _ = (session, server, done);
    Box::new(placeholder_screen("mco.reset.world.title"))
}

/// `RealmsWorldsTab.switchToMinigame`: `new RealmsSelectWorldTemplateScreen("mco.template.title
/// .minigame", templateSelectionCallback, MINIGAME, null, [info lines])`, and on a pick
/// `SwitchMinigameTask` in a `RealmsLongRunningMcoTaskScreen`. `done` fires once the minigame
/// runs (back to the Configure World screen, which fetches the realm again); a cancelled pick
/// just goes back.
#[must_use]
pub fn switch_to_minigame(
    session: Arc<Realms>,
    server: RealmsServer,
    done: FlowDone,
) -> Box<dyn Screen> {
    let _ = (session, server, done);
    Box::new(placeholder_screen("mco.template.title.minigame"))
}

/// `new RealmsLongRunningMcoTaskScreen(newScreen, new SwitchSlotTask(serverId, slot, callback))`:
/// switches realm `server_id` to `slot` (`RealmsWorldsTab.switchToFullSlot`,
/// `RealmsBrokenWorldScreen`). `done` is the callback, fired once the slot is active.
#[must_use]
pub fn switch_slot(
    session: Arc<Realms>,
    server_id: i64,
    slot: i32,
    done: FlowDone,
) -> Box<dyn Screen> {
    let _ = (session, server_id, slot, done);
    Box::new(placeholder_screen("mco.configure.world.switch.slot"))
}

/// `new RealmsBackupScreen(configurationScreen, serverData.copy(), serverData.activeSlot)`
/// (`RealmsWorldsTab`'s Backups button). A restore ends with the Configure World screen
/// fetching the realm again; `done` fires then.
#[must_use]
pub fn backups(
    session: Arc<Realms>,
    server: RealmsServer,
    slot: i32,
    done: FlowDone,
) -> Box<dyn Screen> {
    let _ = (session, server, slot, done);
    Box::new(placeholder_screen("mco.configure.world.backup"))
}
