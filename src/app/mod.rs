//! The game's window and frame loop.

mod actions;
mod asset_repair;
mod bench;
pub mod cli;
mod dialogs;
mod frame;
mod friends;
#[cfg(feature = "hdr")]
mod hdr;
mod heartbeat;
pub mod input;
mod low_memory;
mod pad_keyboard;
mod pad_menu;
mod pads;
mod reload;
pub mod screen_stack;
mod screenshot;
mod settings;
mod shaderpack;
mod startup;
mod toasts;
mod world_icon;

use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::game::InWorld;
use crate::game::world_resources::{PendingBake, WorldResources};
use crate::render::ActiveRenderer;
use cli::LaunchOptions;
use input::InputState;
use melon_assets::assets::Assets;
use melon_assets::i18n::Lang;
use melon_audio::AudioEngine;
use melon_audio::music::{MusicManager, Situation};
use melon_base::gfx::quad::DrawList;
use melon_core::music::MENU;
use melon_gui::assets::GuiAssets;
use melon_gui::panorama::Panorama;
use melon_gui::screen::{GuiScale, ScreenContext};
use melon_gui::screens::ingame::death::DeathScreen;
use melon_gui::screens::ingame::loading::LevelLoadingScreen;
use melon_gui::screens::ingame::pause::PauseScreen;
use melon_gui::screens::menu::connecting::{ConnectingScreen, disconnected_screen};
use melon_gui::screens::social::feed::ListedPlayer;
use melon_net::join::{Joined, Target, Transfer};
use melon_net::login::DisconnectionDetails;
use melon_protocol::component::Component;
use melon_settings::options::Config;
use melon_settings::options::Toggle;
use screen_stack::ScreenStack;

/// Runs the game until its window closes.
///
/// # Errors
///
/// When the window, the renderer or the first resources can't be made.
pub fn run(options: LaunchOptions, assets: Assets, mut config: Config) -> anyhow::Result<()> {
    if let Some(bench) = &options.bench {
        bench::override_config(&mut config, bench);
    } else {
        melon_net::friends::start(assets.launcher_dir());
    }
    let event_loop = EventLoop::new()?;
    let mut app = App {
        state: None,
        startup: Some(Startup {
            assets,
            config,
            options,
        }),
    };
    let ran = event_loop.run_app(&mut app);
    // `Minecraft.destroy`: the friends see the player go offline.
    melon_net::friends::shutdown();
    ran?;
    Ok(())
}

/// What the window is opened with, used up once it is.
struct Startup {
    assets: Assets,
    config: Config,
    options: LaunchOptions,
}

struct App {
    state: Option<RunningState>,
    startup: Option<Startup>,
}

/// What every screen and frame reads.
struct Env {
    assets: Assets,
    gui_assets: GuiAssets,
    /// The texture slots `gui_assets` was uploaded to, reused by a reload.
    gui_textures: Vec<melon_base::gfx::TextureId>,
    lang: Lang,
    audio: AudioEngine,
    /// `options.txt`, as the options screens last changed it.
    config: Config,
    /// Shift, Alt and Control as they are held now.
    modifiers: melon_gui::screen::Modifiers,
    /// What the display, OS, compositor and Vulkan say about HDR.
    hdr: melon_gui::screens::options::hdr_status::HdrStatus,
    /// The graphics API the renderer came up on.
    graphics_api: melon_base::gfx::Api,
}

impl Env {
    /// What input and ticks in the world read from the rest of the client.
    fn world_context(&self, scale: GuiScale) -> crate::game::controls::WorldContext<'_> {
        crate::game::controls::WorldContext {
            lang: &self.lang,
            config: &self.config,
            font: &self.gui_assets.font,
            size: scale.virtual_size(),
            gui_scale: scale.scale(),
        }
    }

    fn ctx(&self, scale: GuiScale) -> ScreenContext<'_> {
        ScreenContext {
            assets: &self.gui_assets,
            lang: &self.lang,
            audio: &self.audio,
            config: &self.config,
            assets_root: self.assets.root(),
            game_dir: self.assets.game_dir(),
            account_dir: self.assets.launcher_dir(),
            scale,
            modifiers: self.modifiers,
            hdr: &self.hdr,
            graphics_api: self.graphics_api,
        }
    }
}

struct RunningState {
    renderer: ActiveRenderer,
    window: Window,
    env: Env,
    screens: ScreenStack,
    /// 3D scene behind the menus. `None` if cubemap textures are missing.
    background: Option<Panorama>,
    /// Uploaded on the first join and kept, since the renderer can't free all of it.
    world_resources: Option<WorldResources>,
    /// Their CPU half, made ahead while no world has them yet.
    pending_bake: Option<PendingBake>,
    world: Option<InWorld>,
    /// What outlives the worlds, as vanilla's `Camera` and `Hud` do.
    lasting: crate::game::Lasting,
    /// `Minecraft.pause`, see [`RunningState::update_pause`].
    game_paused: bool,
    input: InputState,
    last_frame: Instant,
    /// When the framerate limit lets the next frame start.
    next_frame: Option<Instant>,
    /// The GPU dropped the device (`VK_ERROR_DEVICE_LOST`): nothing can be
    /// drawn any more, the game ends after this frame.
    device_lost: bool,
    /// The UI's quads, cleared and refilled every frame.
    draw_list: DrawList,
    /// `--bench`: the run being recorded.
    bench: Option<bench::BenchRun>,
    /// The singleplayer world's picture for the world list.
    world_icon: world_icon::WorldIcon,
    /// F3's refresh rate and when the monitor was last asked for it.
    refresh_rate: Option<(Instant, Option<String>)>,
    /// F2's pictures: the one asked for and the ones being written.
    screenshots: screenshot::Screenshots,
    /// A capture on its way back for the world icon or the tester.
    capture_for: Option<frame::CaptureFor>,
    /// The volume sliders' sounds outside a world.
    sound_preview: melon_audio::preview::SoundPreview,
    music: MusicManager,
    /// The shader pack running and the one loading.
    shader_packs: shaderpack::ShaderPacks,
    /// The log file's line every few seconds.
    heartbeat: heartbeat::Heartbeat,
    /// Frames failing for lack of memory, and the free RAM.
    low_memory: low_memory::LowMemory,
    /// Controllers and the other input devices, by device.
    pads: pads::Pads,
    /// Sounds a prepare left out, being added.
    asset_repair: asset_repair::AssetRepair,
}

impl RunningState {
    /// The window's size and the GUI scale option.
    fn scale(&self) -> GuiScale {
        let size = self.window.inner_size();
        GuiScale::new(self.env.config.gui_scale, size.width, size.height)
    }

    fn gui_size(&self) -> (f32, f32) {
        self.scale().virtual_size()
    }

    fn paused(&self) -> bool {
        self.world.is_some() && !self.screens.is_empty()
    }

    fn overlay_open(&self) -> bool {
        self.world.as_ref().is_some_and(InWorld::overlay_open)
    }

    /// `Minecraft.pause`: a singleplayer world not open to others, behind a
    /// screen that pauses (`Gui.isPausing`). Sets it, and tells the sounds
    /// and the integrated server. Most overlays don't pause: they are vanilla's
    /// container, chat and game mode switcher screens (`isPauseScreen` false).
    fn update_pause(&mut self) {
        let paused = self.world.as_ref().is_some_and(|world| {
            world
                .integrated_server()
                .is_some_and(|server| server.published().is_none())
                && self.screens.top().map_or_else(
                    || world.overlay_pauses(),
                    melon_gui::screen::Screen::is_pause_screen,
                )
        });
        if paused != self.game_paused {
            self.game_paused = paused;
            self.env.audio.set_paused(paused);
        }
        if let Some(server) = self.world.as_ref().and_then(InWorld::integrated_server) {
            server.set_paused(paused);
        }
    }

    /// The sounds, languages and panorama the asset completion added.
    fn poll_asset_repair(&mut self) {
        if !self.asset_repair.finished() {
            return;
        }
        self.env.audio.reload_sounds(&self.env.assets);
        self.env.lang = Lang::load(&self.env.assets, self.env.config.lang);
        self.screens.refresh_lang(&self.env.lang);
        if let Some(world) = &mut self.world {
            world.refresh_lang(&self.env.lang);
        }
        if let Some(old) = self.background.take() {
            old.release(&mut self.renderer);
        }
        self.background = startup::load_panorama(&mut self.renderer, &self.env.assets);
    }

    /// The menu's music, or what fits where the player is.
    fn update_music(&mut self, dt: Duration) {
        // A benchmark measures the game, not a song's decoding.
        if self.bench.is_some() {
            return;
        }
        let (music, volume) = self
            .world
            .as_ref()
            .map_or((Some(&MENU), 1.0), InWorld::situational_music);
        let now = Situation {
            music,
            volume,
            frequency: self.env.config.music_frequency,
            dimension: self.world.as_ref().map(InWorld::dimension),
            loading: self
                .screens
                .top()
                .is_some_and(melon_gui::screen::Screen::is_level_loading),
        };
        self.music.update(&self.env.audio, dt, &now);
        let song = self
            .music
            .song()
            // `Identifier.toShortLanguageKey`.
            .map(|file| file.replace([':', '/'], "."));
        let audible = toasts::music_audible(&self.env.config);
        let mut shown = melon_gui::toast::manager();
        shown.set_song(song.as_deref().map(|key| self.env.lang.get_dynamic(key)));
        shown.set_music_toast(self.env.config.music_toast, audible);
        if self.music.announce(audible) {
            shown.show_now_playing();
        }
    }

    /// Pops one screen.
    fn close_top_screen(&mut self) {
        let scale = self.scale();
        let ctx = self.env.ctx(scale);
        self.screens.close_top(self.world.is_some(), &ctx);
    }

    /// Handles what this frame's packets changed: a rejoin, the player dying or respawning.
    fn after_receive(&mut self, mut received: crate::game::Received) {
        if let Some((info, events)) = received.rejoined.take()
            && let Some(mut world) = self.world.take()
        {
            self.lasting = world.lasting();
            let seen = world.take_seen_players();
            let joined = world.rejoin(&mut self.renderer, *info, events);
            self.enter_world(joined, seen);
        }
        let scale = self.scale();
        let ui = self.env.world_context(scale);
        let Some(world) = &mut self.world else { return };
        if received.died && !world.shows_death_screen() {
            // `handlePlayerCombatKill` with `immediate_respawn`: no screen, straight back.
            world.respawn();
        } else if received.died {
            world.close_overlay(&ui);
            let hardcore = world.hardcore();
            let death = DeathScreen::new(hardcore).with_social(world.social_feed(&self.env.config));
            self.screens.clear();
            self.screens.push(Box::new(death), &self.env.ctx(scale));
        } else if received.revived {
            self.screens.clear();
        }
        if let Some(reason) = received.loading {
            let portal = self
                .world_resources
                .as_ref()
                .and_then(super::game::world_resources::WorldResources::nether_portal_sprite);
            world.close_overlay(&ui);
            self.screens.clear();
            let screen = LevelLoadingScreen::new(reason, portal);
            self.screens.push(Box::new(screen), &self.env.ctx(scale));
        } else if received.loaded
            && self
                .screens
                .top()
                .is_some_and(melon_gui::screen::Screen::is_level_loading)
        {
            self.screens.clear();
        }
    }

    /// Plays the world `joined`; `seen` are the players met on the way there.
    fn enter_world(&mut self, joined: Joined, seen: Vec<ListedPlayer>) {
        if self.world_resources.is_none() {
            let baked = self.pending_bake.take().and_then(PendingBake::finish);
            match WorldResources::load(&mut self.renderer, &self.env.assets, baked) {
                Ok(loaded) => self.world_resources = Some(loaded),
                Err(e) => {
                    self.show_failure(Component::from(format!("{e:#}")).into());
                    return;
                }
            }
        }
        let mut world = InWorld::enter(joined, self.env.assets.game_dir(), self.lasting);
        world.remember_players(seen);
        melon_gui::item_index::rebuild(&self.env.lang);
        world.set_chat_settings(&self.env.config.chat, &self.env.gui_assets.font);
        world.set_server_distances(&self.env.config);
        world.set_smooth_lighting(self.env.config.toggles.on(Toggle::SmoothLighting));
        world.set_cutout_leaves(self.env.config.toggles.on(Toggle::CutoutLeaves));
        world.set_entity_shadows(self.env.config.toggles.on(Toggle::EntityShadows));
        world.set_compact_translucent(self.renderer.compact_translucent());
        world.set_chunk_builder(self.env.config.chunk_builder);
        if let Some(assets) = &self.world_resources {
            world.set_tints(&assets.colormaps, self.env.config.biome_blend);
        }
        if let Some(run) = &mut self.bench {
            world.start_bench(self.env.config.render_distance, &run.options);
            run.start(&mut self.renderer, &self.env.config);
        }
        // `Minecraft.setLevel` -> `updateLevelInEngines`: the menu's music ends.
        self.env.audio.stop_all();
        self.screens.enter_world();
        self.world = Some(world);
        let ctx = self.env.ctx(self.scale());
        let screen = LevelLoadingScreen::new(crate::game::LoadingReason::Other, None);
        self.screens.push(Box::new(screen), &ctx);
    }

    /// Leaves the world for the menus it was joined from, dropping the connection.
    fn leave_world(&mut self, reason: Option<DisconnectionDetails>) {
        let Some(world) = self.world.take() else {
            return;
        };
        melon_assets::assets::packs::server::end();
        self.drop_world(world);
        if let Some(reason) = reason {
            self.show_failure(reason);
        } else {
            let scale = self.scale();
            let ctx = self.env.ctx(scale);
            if let Some(top) = self.screens.top_mut() {
                top.on_resume(&ctx);
            }
        }
    }

    /// Goes on to the server the last one named (`handleTransfer`), out of the world or while
    /// still joining. Unlike [`Self::leave_world`] it leaves the server's packs on.
    fn transfer(&mut self, transfer: Box<Transfer>, seen: Vec<ListedPlayer>) {
        let request = &transfer.request;
        melon_base::info!("Transferring to {}:{}", request.host, request.port);
        let world = self.world.take();
        let in_world = world.is_some();
        match world {
            Some(world) => self.drop_world(world),
            None => melon_net::dialog::connection::end(),
        }
        let ctx = self.env.ctx(self.scale());
        let screen = ConnectingScreen::new(Target::Transfer(transfer), &ctx).with_seen(seen);
        if in_world {
            self.screens.push(Box::new(screen), &ctx);
        } else {
            self.screens.replace_with_dialogs(Box::new(screen), &ctx);
        }
    }

    /// Ends `world` and its connection, back to the menus it was joined from.
    fn drop_world(&mut self, mut world: InWorld) {
        melon_net::dialog::connection::end();
        self.lasting = world.lasting();
        // `Hud.onDisconnected`.
        melon_gui::toast::manager().clear();
        // `Minecraft.disconnect` -> `updateLevelInEngines(null)`: silence.
        self.env.audio.stop_all();
        self.game_paused = false;
        self.env.audio.set_paused(false);
        world.release(&mut self.renderer);
        let integrated = world.is_integrated();
        drop(world);
        self.screens.leave_world(integrated);
        self.resize_gui();
        self.input.release_cursor(&self.window);
    }

    fn show_failure(&mut self, details: DisconnectionDetails) {
        melon_base::warn!("Connection lost: {}", details.reason.plain_text());
        if self.screens.is_empty() {
            return;
        }
        let ctx = self.env.ctx(self.scale());
        let screen = disconnected_screen("disconnect.lost", details, "gui.toTitle");
        self.screens.push(Box::new(screen), &ctx);
    }

    pub(super) fn open_pause_menu(&mut self) {
        let local_server = self.world.as_ref().is_some_and(InWorld::is_integrated);
        // `Minecraft.pauseGame`: a bow mid-draw is let go without a shot.
        if let Some(world) = &mut self.world {
            world.cancel_using_item();
        }
        let scale = self.scale();
        let addition = melon_net::dialog::connection::pause_screen_addition();
        let mut pause = PauseScreen::new(local_server, addition, &self.env.lang);
        if let Some(world) = &mut self.world {
            pause = pause.with_social(world.social_feed(&self.env.config));
        }
        self.screens.push(Box::new(pause), &self.env.ctx(scale));
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.state.is_none()
            && let Err(e) = self.init(event_loop)
        {
            melon_base::warn!("Start-up failed: {e:#}");
            melon_base::diagnose::fatal(&e);
            event_loop.exit();
        }
    }

    /// The framerate limit's wait: the next frame once its time has come.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = &mut self.state else { return };
        if let Some(next) = state.next_frame
            && Instant::now() >= next
        {
            state.next_frame = None;
            event_loop.set_control_flow(ControlFlow::Wait);
            state.window.request_redraw();
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if let Some(state) = &mut self.state {
            let started = Instant::now();
            state.pads.feed_device_event(id, &event);
            state.device_event(event);
            state.count_event(started);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = &mut self.state else { return };
        if state.window.id() != window_id {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => state.redraw(event_loop),
            WindowEvent::Resized(size) => {
                let started = Instant::now();
                let size = melon_base::gfx::drawable_size(&state.window, size);
                state.renderer.resize(size.width, size.height);
                state.resize_gui();
                state.count_event(started);
            }
            event => {
                let started = Instant::now();
                state.pads.feed_window_event(&event);
                state.input_event(event, event_loop);
                state.count_event(started);
            }
        }
    }
}
