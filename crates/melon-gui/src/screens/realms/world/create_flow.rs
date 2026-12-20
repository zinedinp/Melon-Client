//! `RealmsCreateWorldFlow`: a new world for a Realm's slot, set up in Melon's Create World
//! screen, written into a temporary folder and uploaded, behind an `AlertScreen` whose Cancel
//! stops the upload.
//!
//! Vanilla has its integrated server's `WorldData` write the folder; Melon writes the same
//! files ([`melon_net::singleplayer::write_new_level`], the game rules, the data packs) for a
//! world never played, and the Realm generates it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{SystemTime, UNIX_EPOCH};

use melon_net::singleplayer::{self, data_packs, rules};
use melon_services::realms::RealmsServiceError;
use melon_services::realms::dto::RealmsServer;
use melon_services::realms::transfer::{RealmsUploadError, RealmsWorldUpload, UploadStatusTracker};

use super::{replacing, upload_slot};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext};
use crate::screens::menu::create_world::{CreateWorldScreen, NewWorld};
use crate::screens::realms::common::FlowDone;
use crate::screens::realms::common::error::RealmsGenericErrorScreen;
use crate::screens::realms::common::session::Realms;
use crate::screens::realms::connect;
use crate::screens::realms::create_realm::RealmCreationTask;
use crate::widgets::button::Button;
use crate::widgets::layout::BUTTON_H;
use crate::widgets::{Rect, Ui};

/// `RealmsResetWorldScreen.CREATE_WORLD_RESET_TASK_TITLE`: the alert's title.
const TITLE: &str = "mco.create.world.reset.title";
/// The error screen's message when the world can't be made or uploaded.
const FAILED: &str = "mco.create.world.failed";

/// `RealmsCreateWorldFlow.createWorld(minecraft, returnScreen, lastScreen, slot, realmsServer,
/// realmCreationTask)`: the Create World screen, whose Create makes and uploads the world. The
/// reset world screen is `lastScreen` (cancels and failures come back to it); `done` is the
/// way back to `returnScreen`, the screen below it.
#[must_use]
pub fn create_world(
    session: Arc<Realms>,
    server: RealmsServer,
    slot: i32,
    creation: Option<RealmCreationTask>,
    done: FlowDone,
    ctx: &ScreenContext,
) -> ScreenAction {
    ScreenAction::open(CreateWorldScreen::new_with_callback(
        ctx,
        move |world, _ctx| {
            ScreenAction::Replace(Box::new(CreatingWorldScreen::start(
                Arc::clone(&session),
                server.clone(),
                slot,
                creation.clone(),
                done.clone(),
                world,
            )))
        },
    ))
}

/// Why the flow failed.
#[derive(Debug)]
enum CreateError {
    /// `createTemporaryWorldFolder` failed: `Failed to create temporary world folder`.
    Folder(std::io::Error),
    /// `RealmCreationTask` failed.
    Creation(RealmsServiceError),
    /// `packAndUpload` failed.
    Upload(RealmsUploadError),
}

/// `Files.createTempDirectory("minecraft_realms_world_upload")`'s path.
fn temporary_world_folder() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    std::env::temp_dir().join(format!(
        "minecraft_realms_world_upload{}{nanos}{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

/// `createTemporaryWorldFolder`: `level.dat` and the generation settings, the game rules, and
/// the data packs moved in as `datapacks`.
fn write_world_folder(folder: &Path, world: &NewWorld) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    singleplayer::write_new_level(folder, &world.settings)?;
    rules::write_changes(folder, &world.rules)?;
    if let Some(packs) = &world.data_packs {
        data_packs::copy_into(packs, &data_packs::folder(folder))?;
    }
    Ok(())
}

/// The `AlertScreen(realmsWorldUpload::cancel, mco.create.world.reset.title, empty, Cancel,
/// false)` the flow shows while it writes the world, names a new realm
/// (`realmCreationTask.run()`) and uploads; then the next screen.
struct CreatingWorldScreen {
    session: Arc<Realms>,
    server: RealmsServer,
    /// A new realm is played once its world is up (`RealmsMainScreen.play`).
    new_realm: bool,
    done: FlowDone,
    upload: Arc<RealmsWorldUpload>,
    result: Receiver<Result<(), CreateError>>,
    mouse: (f32, f32),
    width: f32,
    height: f32,
}

impl CreatingWorldScreen {
    /// The world written, the realm named and the upload started on a worker.
    fn start(
        session: Arc<Realms>,
        server: RealmsServer,
        slot: i32,
        creation: Option<RealmCreationTask>,
        done: FlowDone,
        world: NewWorld,
    ) -> Self {
        let client = session.client();
        let folder = temporary_world_folder();
        let settings = &world.settings;
        let realms_slot = upload_slot(
            slot,
            settings.game_mode,
            settings.difficulty,
            &settings.name,
            &client.version().name,
        );
        let upload = Arc::new(RealmsWorldUpload::new(
            Arc::clone(&client),
            folder.clone(),
            realms_slot,
            server.id,
            Arc::new(UploadStatusTracker::new()),
            false,
        ));
        let (sender, result) = channel();
        let worker = Arc::clone(&upload);
        let new_realm = creation.is_some();
        let spawned = std::thread::Builder::new()
            .name("Realms create world".into())
            .spawn(move || {
                let outcome = (|| {
                    write_world_folder(&folder, &world).map_err(CreateError::Folder)?;
                    if let Some(creation) = creation {
                        client
                            .initialize_realm(creation.realm_id, &creation.name, &creation.motd)
                            .map_err(CreateError::Creation)?;
                    }
                    worker.pack_and_upload().map_err(CreateError::Upload)
                })();
                let _ = std::fs::remove_dir_all(&folder);
                if let Some(packs) = &world.data_packs {
                    let _ = std::fs::remove_dir_all(packs);
                }
                let _ = sender.send(outcome);
            });
        if let Err(error) = spawned {
            melon_base::warn!("Realms world creation not started: {error}");
        }
        Self {
            session,
            server,
            new_realm,
            done,
            upload,
            result,
            mouse: (-1.0, -1.0),
            width: 0.0,
            height: 0.0,
        }
    }

    /// `AlertScreen`'s button: 150 wide at `clamp(90 + 12, height / 6 + 96, height - 24)`.
    fn button(&self) -> Rect {
        let top = (self.height / 6.0).floor() + 96.0;
        let y = 102.0_f32.max(top).min(self.height - 24.0);
        Rect::new(((self.width - 150.0) / 2.0).floor(), y, 150.0, BUTTON_H)
    }

    /// `packAndUpload().handleAsync`.
    fn finished(&self, outcome: Result<(), CreateError>) -> ScreenAction {
        match outcome {
            Ok(()) => {
                // `fetchServerData` on the configure screen and the server list refreshed: the
                // flow's end does both.
                self.session.refresh_server_list();
                self.done.finish();
                if self.new_realm {
                    replacing(connect::play(&self.session, &self.server, true))
                } else {
                    ScreenAction::Back
                }
            }
            Err(CreateError::Upload(RealmsUploadError::Canceled)) => ScreenAction::Back,
            Err(error) => {
                match &error {
                    CreateError::Folder(error) => {
                        melon_base::warn!("Failed to create temporary world folder: {error}");
                    }
                    CreateError::Creation(error) => {
                        melon_base::warn!("Couldn't create world: {error}");
                    }
                    CreateError::Upload(error) => {
                        if let Some(status) = error.status_message() {
                            melon_base::warn!("Failed to create realms world {status}");
                        } else {
                            melon_base::warn!("Failed to create realms world: {error}");
                        }
                    }
                }
                ScreenAction::Replace(Box::new(RealmsGenericErrorScreen::generic(FAILED)))
            }
        }
    }
}

impl Screen for CreatingWorldScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        (self.width, self.height) = ctx.size();
    }

    fn poll(&mut self) -> ScreenAction {
        match self.result.try_recv() {
            Ok(outcome) => self.finished(outcome),
            Err(TryRecvError::Empty) => ScreenAction::None,
            Err(TryRecvError::Disconnected) => self.finished(Err(CreateError::Upload(
                RealmsUploadError::failed("The upload stopped"),
            ))),
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
    }

    fn cursor(&self) -> CursorKind {
        if self.button().contains(self.mouse.0, self.mouse.1) {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        }
    }

    /// Cancel: `realmsWorldUpload.cancel()`; the screen goes once the upload stops.
    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.button().contains(x, y) {
            ctx.click();
            self.upload.cancel();
        }
        ScreenAction::None
    }

    /// `shouldCloseOnEsc` is false.
    fn closes_on_escape(&self) -> bool {
        false
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(ScreenAction::None)
    }

    /// The title on y 70, the button.
    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let title = ui.tr(TITLE);
        ui.centered(title, (self.width / 2.0).floor(), 70.0, [1.0; 4]);
        let rect = self.button();
        let mut button = Button::new("gui.cancel", rect.x, rect.y, rect.w, rect.h);
        button.hovered = rect.contains(self.mouse.0, self.mouse.1);
        button.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_net::singleplayer::{Difficulty, WorldCreationMode, WorldSettings};

    #[test]
    fn the_temporary_world_has_a_level_and_its_rules_and_packs() {
        let folder = temporary_world_folder();
        assert!(
            folder
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("minecraft_realms_world_upload"))
        );
        assert_ne!(folder, temporary_world_folder());
        let packs = folder.with_extension("packs");
        std::fs::create_dir_all(packs.join("mine")).unwrap();
        std::fs::write(packs.join("mine").join("pack.mcmeta"), b"{}").unwrap();
        let world = NewWorld {
            settings: WorldSettings {
                name: "Realm".into(),
                game_mode: WorldCreationMode::Creative,
                difficulty: Difficulty::Peaceful,
                ..WorldSettings::default()
            },
            rules: rules::Changes::new(),
            data_packs: Some(packs.clone()),
        };
        write_world_folder(&folder, &world).unwrap();
        assert!(folder.join("level.dat").is_file());
        assert!(
            data_packs::folder(&folder)
                .join("mine")
                .join("pack.mcmeta")
                .is_file()
        );
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::remove_dir_all(&packs);
    }
}
