//! The game's window and frame loop.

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
mod pads;
mod reload;
pub mod screen_stack;
mod screenshot;
mod settings;
mod shaderpack;
mod toasts;
mod world_icon;

use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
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
use melon_base::gfx::quad::DrawList;
use melon_base::platform::{copy_to_clipboard, open_url};
use melon_gui::assets::GuiAssets;
use melon_gui::panorama::Panorama;
use melon_gui::screen::{GuiScale, ScreenAction, ScreenContext};
use melon_gui::screens::ingame::death::DeathScreen;
use melon_gui::screens::ingame::loading::LevelLoadingScreen;
use melon_gui::screens::ingame::pause::PauseScreen;
use melon_gui::screens::menu::connecting::{ConnectingScreen, disconnected_screen};
use melon_gui::screens::menu::mods_preparing::{ModsPreparingScreen, prepare_mods};
use melon_gui::screens::menu::title::TitleScreen;
use melon_net::join::{Joined, Target};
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
        bench::override_config(&mut config, bench.render_distance, bench.hdr);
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

/// The game's window, 854 × 480 and centred; a benchmark's fullscreen from
/// the first frame (the window manager takes its time with a switch made
/// later, and the run would start small).
fn create_window(event_loop: &ActiveEventLoop, bench: bool) -> anyhow::Result<Window> {
    let mut attributes = Window::default_attributes()
        .with_title(low_memory::TITLE)
        .with_inner_size(LogicalSize::new(854.0, 480.0));
    if bench {
        let largest = bench::largest_monitor(event_loop.available_monitors());
        attributes =
            attributes.with_fullscreen(Some(winit::window::Fullscreen::Borderless(largest)));
    }
    Ok(melon_base::platform::create_centered_window(
        event_loop, attributes,
    )?)
}

/// The GUI's sprites and font from the packs; when they fail, from the
/// defaults alone.
fn load_gui_assets(renderer: &mut ActiveRenderer, assets: &Assets) -> anyhow::Result<GuiAssets> {
    match GuiAssets::load(renderer, assets) {
        Ok(gui_assets) => Ok(gui_assets),
        Err(e) => {
            melon_base::warn!("Resource packs not loaded, using the defaults: {e:#}");
            let mut stack = melon_assets::assets::packs::ResourceStack::default();
            if cfg!(feature = "mods") {
                stack
                    .packs
                    .extend(melon_assets::assets::packs::repository::discover_mods(
                        assets.game_dir(),
                    ));
            }
            melon_assets::assets::packs::activate(stack);
            if cfg!(feature = "mods") {
                melon_world::creative_tabs::apply_from_game_dir(assets.game_dir());
            }
            reload::apply_gui_shaders(renderer, assets);
            reload::apply_post_chains(renderer, assets);
            let (failed, _) = renderer.take_tracked();
            for t in failed {
                renderer.free_texture(t);
            }
            renderer.track_textures();
            GuiAssets::load(renderer, assets)
        }
    }
}

impl RunningState {
    /// The title screen, and over it the join or benchmark `options` ask for.
    fn open_first_screens(
        &mut self,
        splashes: &[String],
        options: LaunchOptions,
    ) -> anyhow::Result<()> {
        let game_dir = self.env.assets.game_dir().to_path_buf();
        let starts_at_once = options.join.is_some() || options.bench.is_some();
        // Without `mods` there is nothing to prepare, whatever the launcher passes.
        let prepare = cfg!(feature = "mods") && !options.mods_prepared;
        if prepare && starts_at_once {
            // A join or benchmark starts at once: the mods first, without a bar.
            match prepare_mods(&game_dir, |id, message| {
                melon_base::info!("{id}: {message}");
            }) {
                Ok(true) => self.reload_resources(),
                Ok(false) => {}
                Err(e) => melon_base::warn!("Zip mods not prepared: {e}"),
            }
        }
        let scale = self.scale();
        let ctx = self.env.ctx(scale);
        let title = TitleScreen::new(splashes, &ctx);
        self.screens.push(Box::new(title), &ctx);
        if prepare && !starts_at_once {
            self.screens
                .push(Box::new(ModsPreparingScreen::new(&game_dir)), &ctx);
        }
        if let Some(address) = options.join {
            let connecting = ConnectingScreen::new(Target::Server(address), &ctx);
            self.screens.push(Box::new(connecting), &ctx);
        } else if let Some(bench_options) = options.bench {
            let target = bench::prepare_world(self.env.assets.game_dir(), bench_options.scene)?;
            let connecting = ConnectingScreen::new(target, &ctx);
            self.screens.push(Box::new(connecting), &ctx);
            self.bench = Some(bench::BenchRun::new(bench_options));
        }
        Ok(())
    }
}

impl App {
    fn init(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let Some(Startup {
            assets,
            config,
            options,
        }) = self.startup.take()
        else {
            return Ok(());
        };
        let window = create_window(event_loop, options.bench.is_some())?;

        let display = melon_base::display::query(&window);
        for line in display.lines() {
            melon_base::info!("{line}");
        }
        let mut renderer = ActiveRenderer::new(
            &window,
            options.api,
            options.validation,
            config.hdr.wants_hdr_scene(),
        )?;
        reload::activate_packs(&assets, &config);
        reload::apply_gui_shaders(&mut renderer, &assets);
        reload::apply_post_chains(&mut renderer, &assets);
        renderer.track_textures();
        let gui_assets = load_gui_assets(&mut renderer, &assets)?;
        let (gui_textures, _) = renderer.take_tracked();
        let lang = Lang::load(&assets, config.lang);
        let splashes = melon_gui::text::splash::load_splashes(&assets);
        let audio = AudioEngine::init(
            &assets,
            &config.sound_device,
            config.speaker_layout.channels(),
            config.toggles.on(Toggle::DirectionalAudio),
        );
        audio.set_volumes(&config.sound_volumes);
        let background = load_panorama(&mut renderer, &assets);
        let pending_bake =
            PendingBake::start(assets.root().to_path_buf(), renderer.max_texture_side());

        let hdr = melon_gui::screens::options::hdr_status::HdrStatus {
            display,
            surface: renderer.surface_info().clone(),
            output: None,
            dynamic_hdr_error: None,
        };
        let pads = pads::Pads::start(assets.game_dir(), &config.input.pad);
        let asset_repair = asset_repair::AssetRepair::start(assets.root());
        let mut state = RunningState {
            renderer,
            window,
            env: Env {
                assets,
                gui_assets,
                gui_textures,
                lang,
                audio,
                config,
                modifiers: melon_gui::screen::Modifiers::default(),
                hdr,
            },
            screens: ScreenStack::default(),
            background,
            world_resources: None,
            pending_bake,
            world: None,
            lasting: crate::game::Lasting::default(),
            game_paused: false,
            input: InputState::new(),
            last_frame: Instant::now(),
            next_frame: None,
            device_lost: false,
            draw_list: DrawList::new(),
            bench: None,
            world_icon: world_icon::WorldIcon::new(),
            refresh_rate: None,
            screenshots: screenshot::Screenshots::default(),
            capture_for: None,
            sound_preview: melon_audio::preview::SoundPreview::default(),
            shader_packs: shaderpack::ShaderPacks::default(),
            heartbeat: heartbeat::Heartbeat::default(),
            low_memory: low_memory::LowMemory::default(),
            pads,
            asset_repair,
        };
        state.load_pad_glyphs();
        state.open_first_screens(&splashes, options)?;
        if state.bench.is_none()
            && let Some(name) = state.env.config.shader_pack.pack.clone()
        {
            state.load_shader_pack(&name);
        }
        state.apply_display_options();
        if state.bench.is_some() {
            bench::fullscreen_on_largest(&state.window);
        }
        self.state = Some(state);
        Ok(())
    }
}

/// The title screen's panorama, or `None` for the gradient.
fn load_panorama(renderer: &mut ActiveRenderer, assets: &Assets) -> Option<Panorama> {
    match Panorama::load(renderer, assets) {
        Ok(Some(panorama)) => Some(panorama),
        Ok(None) => {
            melon_base::warn!(
                "No panorama (assets/.../title/background/panorama_0..5.png missing or the jar's 1x1 placeholders: \
                 prepared without the asset index): using the gradient"
            );
            None
        }
        Err(e) => {
            melon_base::warn!("Panorama not loaded: {e:#}");
            None
        }
    }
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
    /// and the integrated server. Overlays never pause: they are vanilla's
    /// container, chat and game mode switcher screens (`isPauseScreen` false).
    fn update_pause(&mut self) {
        let paused = self.world.as_ref().is_some_and(|world| {
            world
                .integrated_server()
                .is_some_and(|server| server.published().is_none())
                && self
                    .screens
                    .top()
                    .is_some_and(melon_gui::screen::Screen::is_pause_screen)
        });
        if paused != self.game_paused {
            self.game_paused = paused;
            self.env.audio.set_paused(paused);
        }
        if let Some(server) = self.world.as_ref().and_then(InWorld::integrated_server) {
            server.set_paused(paused);
        }
    }

    /// Carries out what a screen asked for.
    fn apply(&mut self, action: ScreenAction, event_loop: &ActiveEventLoop) {
        match action {
            ScreenAction::None => {}
            ScreenAction::Quit => event_loop.exit(),
            ScreenAction::Back => self.close_top_screen(),
            ScreenAction::Open(screen) => {
                let ctx = self.env.ctx(self.scale());
                self.screens.push(screen, &ctx);
            }
            ScreenAction::Replace(screen) => {
                let ctx = self.env.ctx(self.scale());
                self.screens.replace_top(screen, &ctx);
            }
            ScreenAction::SetLanguage(language) => self.set_language(language),
            ScreenAction::OpenWorldOptions => {
                if let Some(state) = self.world.as_ref().and_then(InWorld::world_options_state) {
                    let ctx = self.env.ctx(self.scale());
                    let screen =
                        melon_gui::screens::ingame::world_options::WorldOptionsScreen::new(state);
                    self.screens.push(Box::new(screen), &ctx);
                }
            }
            ScreenAction::WorldOptions(change) => {
                if let Some(world) = &mut self.world {
                    world.apply_world_options(&change, &self.env.lang, &self.env.gui_assets.font);
                }
                self.close_top_screen();
            }
            ScreenAction::ChangeConfig(change) => {
                let mut config = self.env.config.clone();
                change(&mut config);
                self.set_config(config);
            }
            ScreenAction::EnterWorld(joined) => self.enter_world(*joined),
            ScreenAction::LeaveWorld => self.leave_world(None),
            ScreenAction::Respawn => {
                if let Some(world) = &self.world {
                    world.respawn();
                }
            }
            ScreenAction::OpenUrl(url) => {
                open_url(&url);
                self.close_top_screen();
            }
            ScreenAction::Clipboard(text) => copy_to_clipboard(&text),
            ScreenAction::Copy(text) => {
                copy_to_clipboard(&text);
                self.close_top_screen();
            }
            ScreenAction::SetResourcePacks {
                selected,
                incompatible,
            } => self.set_resource_packs(selected, incompatible),
            ScreenAction::ReloadResources => self.reload_resources(),
            ScreenAction::RequeryDisplay => self.requery_display(),
            ScreenAction::AnswerServerPacks(accept) => {
                self.close_top_screen();
                self.answer_server_packs(accept);
            }
            ScreenAction::Dialog(request) => self.apply_dialog(request),
            ScreenAction::SetShaderPack(settings) => self.set_shader_pack(settings),
            ScreenAction::ReloadShaderPack(name) => {
                self.close_top_screen();
                if self.env.config.shader_pack.pack.as_deref() == Some(name.as_str()) {
                    self.load_shader_pack(&name);
                }
            }
            ScreenAction::ClearShaderCache => self.clear_shader_cache(),
            ScreenAction::ClaimDevice { device, remember } => self.claim_device(device, remember),
            ScreenAction::OpenWithFeed(make) => {
                let feed = self
                    .world
                    .as_mut()
                    .map(|world| world.social_feed(&self.env.config));
                let ctx = self.env.ctx(self.scale());
                self.screens.push(make(feed), &ctx);
            }
            ScreenAction::CloseAll => {
                if self.world.is_some() {
                    self.screens.clear();
                } else {
                    self.close_top_screen();
                }
            }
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

    /// The shader pack screen's Done: `settings`' pack loaded, or none.
    fn set_shader_pack(&mut self, settings: melon_settings::options::ShaderPackSettings) {
        self.close_top_screen();
        let pack = settings.pack.clone();
        self.set_config(Config {
            shader_pack: settings,
            ..self.env.config.clone()
        });
        if let Some(name) = pack {
            self.load_shader_pack(&name);
        } else {
            self.shader_packs.clear();
            self.renderer.thaw();
            if let Err(e) = self.renderer.set_shader_pack(None) {
                melon_base::warn!("Shader pack not unloaded: {e:#}");
            }
        }
    }

    /// The shader pack screen's Clear Cache, unless a pack is loading.
    fn clear_shader_cache(&self) {
        if self.shader_packs.is_loading() {
            melon_base::warn!("Shader cache not cleared: a pack is loading");
        } else if let Err(e) = melon_shaderpack::cache::clear(&shaderpack::cache_root()) {
            melon_base::warn!("Shader cache not cleared: {e}");
        } else {
            melon_base::info!("Shader cache cleared");
        }
    }

    /// Starts loading shader pack `name` behind the loading screen.
    fn load_shader_pack(&mut self, name: &str) {
        let folder = self.env.assets.game_dir().join("shaderpacks");
        let aperture = self.env.config.shader_pack.aperture;
        let progress = self
            .shader_packs
            .start(name, &folder, aperture, shaderpack::cache_root());
        // The world stands still behind the bar while the pack compiles.
        if self.world.is_some()
            && let Err(e) = self.renderer.freeze()
        {
            melon_base::warn!("No frame kept for the shader pack's load: {e:#}");
        }
        let ctx = self.env.ctx(self.scale());
        let screen = melon_gui::screens::menu::shaderpack_loading::ShaderPackLoadingScreen::new(
            name.to_owned(),
            progress,
        );
        self.screens.push(Box::new(screen), &ctx);
    }

    /// A pack the worker finished goes to the renderer, which builds its
    /// pipelines a few each frame behind the bar; once no load runs any
    /// more, the world moves again.
    fn poll_shader_pack(&mut self) {
        /// The frame time the pipelines may take.
        const BUILD_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);
        if let Some(pack) = self.shader_packs.poll()
            && let Err(e) = self.renderer.set_shader_pack(Some(pack))
        {
            self.shader_packs.built(Err(e));
        }
        if self.shader_packs.is_building() {
            let built = self.renderer.build_shader_pack(BUILD_BUDGET);
            self.shader_packs.built(built);
        }
        if !self.shader_packs.is_loading() {
            self.renderer.thaw();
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
        self.background = load_panorama(&mut self.renderer, &self.env.assets);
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
            && let Some(world) = self.world.take()
        {
            self.lasting = world.lasting();
            let joined = world.rejoin(&mut self.renderer, *info, events);
            self.enter_world(joined);
        }
        let scale = self.scale();
        let ui = self.env.world_context(scale);
        let Some(world) = &mut self.world else { return };
        if received.died {
            world.close_overlay(&ui);
            let hardcore = world.hardcore();
            let death = DeathScreen::new(hardcore);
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

    fn enter_world(&mut self, joined: Joined) {
        if self.world_resources.is_none() {
            let baked = self.pending_bake.take().and_then(PendingBake::finish);
            match WorldResources::load(&mut self.renderer, &self.env.assets, baked) {
                Ok(loaded) => self.world_resources = Some(loaded),
                Err(e) => {
                    self.show_failure(format!("{e:#}"));
                    return;
                }
            }
        }
        let mut world = InWorld::enter(joined, self.env.assets.game_dir(), self.lasting);
        melon_gui::item_index::rebuild(&self.env.lang);
        world.set_chat_settings(&self.env.config.chat, &self.env.gui_assets.font);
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
        self.screens.enter_world();
        self.world = Some(world);
        let ctx = self.env.ctx(self.scale());
        let screen = LevelLoadingScreen::new(crate::game::LoadingReason::Other, None);
        self.screens.push(Box::new(screen), &ctx);
    }

    /// Leaves the world for the menus it was joined from, dropping the connection.
    fn leave_world(&mut self, reason: Option<String>) {
        let Some(mut world) = self.world.take() else {
            return;
        };
        melon_assets::assets::packs::server::end();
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

    fn show_failure(&mut self, reason: String) {
        melon_base::warn!("Connection lost: {reason}");
        if self.screens.is_empty() {
            return;
        }
        let ctx = self.env.ctx(self.scale());
        let screen = disconnected_screen("disconnect.lost", reason, "gui.toTitle");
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
            pause = pause.with_social(world.social_feed(&self.env.config), local_server);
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
