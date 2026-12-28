//! What screens ask the app for: `ScreenAction`s carried out.

use winit::event_loop::ActiveEventLoop;

use super::RunningState;
use crate::game::InWorld;
use melon_base::platform::{copy_to_clipboard, open_url};
use melon_gui::screen::{FeedScreen, Screen, ScreenAction};
use melon_gui::screens::ingame::world_options::{WorldOptionsChange, WorldOptionsScreen};
use melon_settings::options::Config;

impl RunningState {
    /// Carries out what a screen asked for.
    pub(super) fn apply(&mut self, action: ScreenAction, event_loop: &ActiveEventLoop) {
        match action {
            ScreenAction::None => {}
            ScreenAction::Quit => event_loop.exit(),
            ScreenAction::Back => self.close_top_screen(),
            ScreenAction::Open(screen) => self.push_screen(screen),
            ScreenAction::Replace(screen) => self.replace_screen(screen),
            ScreenAction::CloseAll => self.close_all_screens(),
            ScreenAction::OpenWorldOptions => self.open_world_options(),
            ScreenAction::OpenWithFeed(make) => self.open_with_feed(make),
            ScreenAction::Dialog(request) => self.apply_dialog(request),
            ScreenAction::SetLanguage(language) => self.set_language(language),
            ScreenAction::ChangeConfig(change) => self.change_config(change),
            ScreenAction::WorldOptions(change) => self.apply_world_options(&change),
            ScreenAction::EnterWorld { joined, seen } => self.enter_world(*joined, seen),
            ScreenAction::Transfer { transfer, seen } => self.transfer(transfer, seen),
            ScreenAction::LeaveWorld => self.leave_world(None),
            ScreenAction::Respawn => self.respawn(),
            ScreenAction::RunCommand(command) => {
                if let Some(world) = &self.world {
                    world.run_confirmed_command(&command);
                }
                self.close_top_screen();
            }
            ScreenAction::SignChat => {
                if let Some(world) = &mut self.world {
                    world.sign_chat();
                }
                self.close_top_screen();
            }
            ScreenAction::WriteSign(lines) => {
                if let Some(world) = &mut self.world {
                    world.write_sign(lines);
                }
            }
            ScreenAction::EditOperatorBlock(edit) => {
                if let Some(world) = &self.world {
                    world.edit_operator_block(&edit);
                }
                self.close_top_screen();
            }
            ScreenAction::OpenUrl(url) => self.then_back(|| open_url(&url)),
            ScreenAction::Copy(text) => self.then_back(|| copy_to_clipboard(&text)),
            ScreenAction::Clipboard(text) => copy_to_clipboard(&text),
            ScreenAction::Rebuild => self.rebuild_top_screen(),
            ScreenAction::SetResourcePacks {
                selected,
                incompatible,
            } => self.set_resource_packs(selected, incompatible),
            ScreenAction::ReloadResources => self.reload_resources(),
            ScreenAction::AnswerServerPacks(accept) => {
                self.close_top_screen();
                self.answer_server_packs(accept);
            }
            ScreenAction::RequeryDisplay => self.requery_display(),
            ScreenAction::SetShaderPack(settings) => self.set_shader_pack(settings),
            ScreenAction::ReloadShaderPack(name) => self.reload_shader_pack(&name),
            ScreenAction::ClearShaderCache => self.clear_shader_cache(),
            ScreenAction::ClaimDevice { device, remember } => self.claim_device(device, remember),
        }
    }

    /// Opens `screen` over the others.
    fn push_screen(&mut self, screen: Box<dyn Screen>) {
        let ctx = self.env.ctx(self.scale());
        self.screens.push(screen, &ctx);
    }

    /// Closes the top screen and opens `screen` in its place.
    fn replace_screen(&mut self, screen: Box<dyn Screen>) {
        let ctx = self.env.ctx(self.scale());
        self.screens.replace_top(screen, &ctx);
    }

    /// `Screen.rebuildWidgets`: the top screen laid out again.
    fn rebuild_top_screen(&mut self) {
        let ctx = self.env.ctx(self.scale());
        if let Some(screen) = self.screens.top_mut() {
            screen.resize(&ctx);
        }
    }

    /// Does `act`, then closes the top screen (a link opened, a text copied).
    fn then_back(&mut self, act: impl FnOnce()) {
        act();
        self.close_top_screen();
    }

    /// `setScreen(null)`: in a world back to the game; in the menus one screen back.
    fn close_all_screens(&mut self) {
        if self.world.is_some() {
            self.screens.clear();
        } else {
            self.close_top_screen();
        }
    }

    /// The pause menu's World Options, for the world it is in.
    fn open_world_options(&mut self) {
        if let Some(state) = self.world.as_ref().and_then(InWorld::world_options_state) {
            self.push_screen(Box::new(WorldOptionsScreen::new(state)));
        }
    }

    /// World Options' Apply Changes, then back.
    fn apply_world_options(&mut self, change: &WorldOptionsChange) {
        if let Some(world) = &mut self.world {
            world.apply_world_options(change, &self.env.lang, &self.env.gui_assets.font);
        }
        self.close_top_screen();
    }

    /// The screen `make` builds from the world's social feed, `None` out of a world.
    fn open_with_feed(&mut self, make: FeedScreen) {
        let feed = self
            .world
            .as_mut()
            .map(|world| world.social_feed(&self.env.config));
        self.push_screen(make(feed));
    }

    /// An options screen's change, applied to a copy of the options and saved; other packs
    /// (High Contrast) are loaded.
    pub(super) fn change_config(&mut self, change: Box<dyn FnOnce(&mut Config)>) {
        let mut config = self.env.config.clone();
        change(&mut config);
        let packs_changed = config.resource_packs != self.env.config.resource_packs;
        self.set_config(config);
        if packs_changed {
            self.reload_resources();
        }
    }

    /// The screens the world opens by itself, beside death and loading. Under
    /// any screen no button stays held: the one that opened it would act again
    /// once it closes.
    pub(super) fn open_world_screens(&mut self) {
        self.ask_to_sign_chat();
        self.sync_sign_editor();
        self.open_operator_screen();
        if self.paused()
            && let Some(world) = &mut self.world
        {
            world.release_buttons();
        }
    }

    /// The notice that the server takes only signed chat, once no other screen is open.
    fn ask_to_sign_chat(&mut self) {
        if self.screens.top().is_none()
            && let Some(question) = self.world.as_mut().and_then(InWorld::signing_question)
        {
            self.push_screen(Box::new(question));
        }
    }

    /// Opens the sign edit screen the server asked for, closes it once the
    /// sign is gone or too far, and sends the text however it was closed.
    fn sync_sign_editor(&mut self) {
        let scale = self.scale();
        let (Some(world), Some(assets)) = (&mut self.world, &mut self.world_resources) else {
            return;
        };
        if let Some(screen) = world.sign_screen(&mut self.renderer, assets) {
            world.close_overlay(&self.env.world_context(scale));
            self.screens.clear();
            self.screens.push(Box::new(screen), &self.env.ctx(scale));
        } else if world.editing_sign() {
            let open = self.screens.edits_sign();
            if open && world.can_edit_sign() {
                return;
            }
            if open {
                self.screens.clear();
            }
            world.finish_sign();
        }
    }

    /// The edit screen of the structure or jigsaw block just clicked.
    fn open_operator_screen(&mut self) {
        if self.screens.top().is_none()
            && let Some(screen) = self.world.as_mut().and_then(InWorld::operator_screen)
        {
            self.push_screen(screen);
        }
    }

    /// The death screen's Respawn.
    fn respawn(&self) {
        if let Some(world) = &self.world {
            world.respawn();
        }
    }

    /// A shader pack's options were saved: back, and the pack loaded again if it runs.
    fn reload_shader_pack(&mut self, name: &str) {
        self.close_top_screen();
        if self.env.config.shader_pack.pack.as_deref() == Some(name) {
            self.load_shader_pack(name);
        }
    }

    /// The resource pack screen's Done: the packs chosen, loaded when they changed.
    fn set_resource_packs(&mut self, selected: Vec<String>, incompatible: Vec<String>) {
        self.close_top_screen();
        let changed = selected != self.env.config.resource_packs;
        self.set_config(Config {
            resource_packs: selected,
            incompatible_resource_packs: incompatible,
            ..self.env.config.clone()
        });
        if changed {
            self.reload_resources();
        }
    }

    /// What the display and the surface say about HDR, asked again.
    fn requery_display(&mut self) {
        self.env.hdr.display = melon_base::display::query(&self.window);
        for line in self.env.hdr.display.lines() {
            melon_base::info!("{line}");
        }
        self.renderer.requery_surface();
        self.env.hdr.surface = self.renderer.surface_info().clone();
        self.apply_display_options();
    }
}
