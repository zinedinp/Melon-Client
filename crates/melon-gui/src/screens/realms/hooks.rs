//! Where the main flow hands over to the screens the later parts port: the Configure World
//! screen (`configure/`), and the reset world and broken world screens (`world/`).
//!
//! Each hook takes what vanilla's constructor takes, Melon-style: the session in place of
//! `RealmsClient.getOrCreate()`, the screen below in place of `lastScreen` (the hook's screen
//! is opened on top of it), and a [`FlowDone`] where vanilla runs a callback that returns to
//! an earlier screen.

use std::sync::Arc;

use melon_services::realms::dto::RealmsServer;

use super::common::FlowDone;
use super::common::session::Realms;
use super::create_realm::RealmCreationTask;
use crate::screen::Screen;

/// `new RealmsConfigureWorldScreen(mainScreen, serverId)`: the Configure World screen of realm
/// `server_id`, over the main screen (`RealmsMainScreen.configureClicked`, `OpenServerTask`'s
/// "configure" ending).
///
/// The main screen refreshes its list when it is the top again; the configure screen calls
/// [`Realms::refresh_server_list`] after a change, as vanilla's `RealmsMainScreen.refreshServerList`.
#[must_use]
pub fn configure_world(session: Arc<Realms>, server_id: i64) -> Box<dyn Screen> {
    Box::new(super::configure::RealmsConfigureWorldScreen::new(
        session, server_id,
    ))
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
    Box::new(super::world::reset::RealmsResetWorldScreen::for_new_realm(
        session, server, creation, done,
    ))
}

/// `new RealmsBrokenWorldScreen(lastScreen, serverId, isMinigame)`: a world that needs a reset
/// or a backup (`GetServerDetailsTask` on error 6006 for the realm's owner).
#[must_use]
pub fn broken_world(session: Arc<Realms>, server_id: i64, is_minigame: bool) -> Box<dyn Screen> {
    Box::new(super::world::broken::RealmsBrokenWorldScreen::new(
        session,
        server_id,
        is_minigame,
    ))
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
    Box::new(super::world::reset::RealmsResetWorldScreen::for_empty_slot(
        session, slot, server, done,
    ))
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
    Box::new(super::world::reset::RealmsResetWorldScreen::for_reset_slot(
        session, server, done,
    ))
}

/// `RealmsWorldsTab.switchToMinigame`: `new RealmsSelectWorldTemplateScreen("mco.template.title
/// .minigame", templateSelectionCallback, MINIGAME, null, [info lines])`, and on a pick
/// `SwitchMinigameTask` in a `RealmsLongRunningMcoTaskScreen`. `done` fires once the minigame
/// runs (back to the Configure World screen, which fetches the realm again); a cancelled pick
/// just goes back.
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "the hooks' signatures are fixed"
)]
pub fn switch_to_minigame(
    session: Arc<Realms>,
    server: RealmsServer,
    done: FlowDone,
) -> Box<dyn Screen> {
    use super::common::task::RealmsLongRunningMcoTaskScreen;
    use super::common::text::{colored, key_component};
    use super::world::{tasks, template::RealmsSelectWorldTemplateScreen};
    use crate::screen::ScreenAction;
    use melon_services::realms::dto::{WorldTemplateType, WorldType};

    /// The info lines' gray (`-4539718`).
    const INFO_COLOR: u32 = 0xBA_BABA;
    let info = |key| colored(key_component(key), INFO_COLOR).into();
    let subtitle = vec![
        info("mco.minigame.world.info.line1"),
        info("mco.minigame.world.info.line2"),
    ];
    let screen = RealmsSelectWorldTemplateScreen::new(
        &Arc::clone(&session),
        "mco.template.title.minigame",
        WorldType::Minigame,
        None,
        subtitle,
        move |template, _| match template {
            // `templateSelectionCallback`: a minigame starts, anything else goes back.
            Some(template) if template.kind == WorldTemplateType::Minigame => {
                let done = done.clone();
                ScreenAction::Replace(Box::new(RealmsLongRunningMcoTaskScreen::new(
                    vec![tasks::switch_minigame_task(
                        session.client(),
                        server.id,
                        template,
                    )],
                    move |()| {
                        done.finish();
                        ScreenAction::Back
                    },
                )))
            }
            _ => ScreenAction::Back,
        },
    );
    Box::new(screen)
}

/// `new RealmsLongRunningMcoTaskScreen(newScreen, new SwitchSlotTask(serverId, slot, callback))`:
/// switches realm `server_id` to `slot` (`RealmsWorldsTab.switchToFullSlot`,
/// `RealmsBrokenWorldScreen`). `done` is the callback, fired once the slot is active.
#[must_use]
#[allow(
    clippy::needless_pass_by_value,
    reason = "the hooks' signatures are fixed"
)]
pub fn switch_slot(
    session: Arc<Realms>,
    server_id: i64,
    slot: i32,
    done: FlowDone,
) -> Box<dyn Screen> {
    use super::common::task::{RealmsLongRunningMcoTaskScreen, Step};
    use crate::screen::ScreenAction;

    let task =
        super::world::tasks::switch_slot_task(session.client(), server_id, slot, Step::Done(()));
    Box::new(RealmsLongRunningMcoTaskScreen::new(vec![task], move |()| {
        done.finish();
        ScreenAction::Back
    }))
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
    Box::new(super::world::backup::RealmsBackupScreen::new(
        session, server, slot, done,
    ))
}
