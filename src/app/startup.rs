//! Opening the game: the window, the renderer on it, the GUI's assets and
//! the first screens.

use std::time::Instant;

use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use super::cli::LaunchOptions;
use super::input::InputState;
use super::screen_stack::ScreenStack;
use super::{
    App, Env, RunningState, Startup, asset_repair, bench, heartbeat, low_memory, pads, reload,
    screenshot, shaderpack, world_icon,
};
use crate::game::world_resources::PendingBake;
use crate::render::ActiveRenderer;
use melon_assets::assets::Assets;
use melon_assets::i18n::Lang;
use melon_audio::AudioEngine;
use melon_base::gfx::quad::DrawList;
use melon_gui::assets::GuiAssets;
use melon_gui::panorama::Panorama;
use melon_gui::screens::menu::connecting::ConnectingScreen;
use melon_gui::screens::menu::mods_preparing::{ModsPreparingScreen, prepare_mods};
use melon_gui::screens::menu::title::TitleScreen;
use melon_net::join::Target;
use melon_settings::options::Toggle;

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
        if self.bench.is_none() {
            asset_repair::download_music(self.env.assets.root());
        }
        Ok(())
    }
}

impl App {
    pub(super) fn init(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let Some(Startup {
            assets,
            mut config,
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
        reload::load_selected_packs(&assets, &mut config);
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
        melon_base::gfx::gui_blocks::set_glint(config.glint_speed, config.glint_strength);
        let background = load_panorama(&mut renderer, &assets);
        let pending_bake =
            PendingBake::start(assets.root().to_path_buf(), renderer.max_texture_side());

        let hdr = melon_gui::screens::options::hdr_status::HdrStatus {
            display,
            surface: renderer.surface_info().clone(),
            output: None,
            dynamic_hdr_error: None,
        };
        let graphics_api = renderer.api();
        let pads = pads::Pads::start(assets.game_dir(), &config.input.pad);
        let asset_repair = asset_repair::AssetRepair::start(assets.root());
        let mut state = RunningState {
            music: melon_audio::music::MusicManager::new(config.music_frequency),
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
                graphics_api,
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
pub(super) fn load_panorama(renderer: &mut ActiveRenderer, assets: &Assets) -> Option<Panorama> {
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
