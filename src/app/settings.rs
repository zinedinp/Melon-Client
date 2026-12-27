//! Changed options, applied and saved at once (`OptionInstance.set`).

use std::time::Duration;

use melon_render::output::PresentMode as Mode;
use winit::window::Fullscreen;

use super::RunningState;
use crate::app::input::InputFlag;
use melon_assets::i18n::Lang;
use melon_assets::i18n::languages::Language;
use melon_net::ClientInfo;
use melon_settings::options::Toggle;
use melon_settings::options::{self, AntiAliasing, AntiAliasingLevel, Config, PresentMode};
use miraculix::cast::Cast;

impl RunningState {
    /// Puts `VSync` and fullscreen as the options say.
    pub(super) fn apply_display_options(&mut self) {
        let requested = match self.env.config.present_mode {
            PresentMode::Auto => None,
            PresentMode::Fifo => Some(Mode::Fifo),
            PresentMode::Mailbox => Some(Mode::Mailbox),
            PresentMode::Immediate => Some(Mode::Immediate),
            PresentMode::FifoLatestReady => Some(Mode::FifoLatestReady),
        };
        self.renderer
            .set_present(self.env.config.toggles.on(Toggle::Vsync), requested);
        self.renderer
            .set_antialiasing(antialiasing(&self.env.config));
        #[cfg(feature = "hdr")]
        {
            self.renderer
                .set_light_gains(light_gains(&self.env.config.hdr.gains));
            self.renderer.set_output(super::hdr::output_settings(
                &self.env.config.hdr,
                &self.env.hdr,
            ));
        }
        let fullscreen = self
            .env
            .config
            .toggles
            .on(Toggle::Fullscreen)
            .then_some(Fullscreen::Borderless(None));
        if self.window.fullscreen().is_some() != fullscreen.is_some() {
            self.window.set_fullscreen(fullscreen);
        }
    }

    /// Lays every screen and overlay out again for the window's GUI size.
    pub(super) fn resize_gui(&mut self) {
        let size = self.gui_size();
        self.screens.resize(&self.env.ctx(self.scale()));
        if let Some(world) = &mut self.world {
            world.resize_overlay(size.0, size.1);
        }
    }

    /// Applies, saves and shows changed options.
    pub(super) fn set_config(&mut self, config: Config) {
        let old = &self.env.config;
        if config == *old {
            return;
        }
        let info = ClientInfo::from_config(&config);
        if info != ClientInfo::from_config(old)
            && let Some(world) = &self.world
        {
            world.send_client_info(&info);
        }
        config.save(self.env.assets.game_dir());
        let rescale = config.gui_scale != old.gui_scale;
        let display = (
            config.toggles.on(Toggle::Vsync),
            config.present_mode,
            config.toggles.on(Toggle::Fullscreen),
            antialiasing(&config),
        ) != (
            old.toggles.on(Toggle::Vsync),
            old.present_mode,
            old.toggles.on(Toggle::Fullscreen),
            antialiasing(old),
        ) || config.hdr != old.hdr;
        if config.sound_device != old.sound_device {
            self.env.audio.set_device(&config.sound_device);
            self.env.audio.play_click();
        }
        if config.toggles.on(Toggle::DirectionalAudio) != old.toggles.on(Toggle::DirectionalAudio) {
            // Vanilla reloads the sound engine, then clicks.
            self.env
                .audio
                .set_directional(config.toggles.on(Toggle::DirectionalAudio));
            self.env.audio.play_click();
        }
        // `Options.createSoundSliderOptionInstance`: outside a world the
        // slider's source is heard (`SoundPreviewHandler.preview`).
        if self.world.is_none()
            && let Some(source) = melon_audio::source::SoundSource::ALL
                .into_iter()
                .find(|&s| {
                    config
                        .sound_volumes
                        .get(s)
                        .partial_cmp(&old.sound_volumes.get(s))
                        != Some(std::cmp::Ordering::Equal)
                })
        {
            let volume = config.sound_volumes.get(source).nearest_as::<f32>();
            self.sound_preview.preview(&self.env.audio, source, volume);
        }
        if config.speaker_layout != old.speaker_layout {
            self.env
                .audio
                .set_channels(config.speaker_layout.channels());
            self.env.audio.play_click();
        }
        if config.sound_volumes != old.sound_volumes {
            self.env.audio.set_volumes(&config.sound_volumes);
        }
        set_shader_options(&config);
        self.env.config = config;
        if display {
            self.apply_display_options();
        }
        if rescale {
            self.resize_gui();
        }
        if let Some(world) = &mut self.world {
            world.set_chat_settings(&self.env.config.chat, &self.env.gui_assets.font);
            world.set_server_distances(&self.env.config);
            world.set_smooth_lighting(self.env.config.toggles.on(Toggle::SmoothLighting));
            world.set_cutout_leaves(self.env.config.toggles.on(Toggle::CutoutLeaves));
            world.set_entity_shadows(self.env.config.toggles.on(Toggle::EntityShadows));
            world.set_chunk_builder(self.env.config.chunk_builder);
            world.set_biome_blend(self.env.config.biome_blend);
        }
        self.screens.refresh_config(&self.env.config);
    }

    /// The language screen's Done with a new language.
    pub(super) fn set_language(&mut self, language: Language) {
        self.env.lang = Lang::load(&self.env.assets, language);
        self.set_config(Config {
            lang: language,
            ..self.env.config.clone()
        });
        self.screens.refresh_lang(&self.env.lang);
        if let Some(world) = &mut self.world {
            world.refresh_lang(&self.env.lang);
        }
        self.resize_gui();
        self.screens.pop_unless_last();
    }

    /// `Options.keyFullscreen`, anywhere.
    pub(super) fn toggle_fullscreen(&mut self) {
        let mut config = self.env.config.clone();
        config.toggles.flip(Toggle::Fullscreen);
        self.set_config(config);
    }

    /// `FramerateLimitTracker.getFramerateLimit`.
    pub(super) fn framerate_limit(&self) -> Option<u32> {
        if let Some(run) = &self.bench {
            return run.options.fps_cap;
        }
        if self.input.flags.on(InputFlag::Occluded) || self.window.is_minimized() == Some(true) {
            return Some(10);
        }
        let config = &self.env.config;
        let limit = config.framerate_limit();
        if config.inactivity_fps_limit == options::InactivityFpsLimit::Afk {
            let idle = self.input.last_input.elapsed();
            if idle > Duration::from_secs(600) {
                return Some(10);
            }
            if idle > Duration::from_secs(60) {
                return Some(limit.map_or(30, |l| l.min(30)));
            }
        }
        if self.world.is_none() {
            return Some(limit.map_or(60, |l| l.min(60)));
        }
        limit
    }
}

/// Hands the options the GUI's shaders read (`Globals`) to where they are filled.
pub(super) fn set_shader_options(config: &Config) {
    melon_base::gfx::gui_blocks::set_glint(config.glint_speed, config.glint_strength);
    melon_base::gfx::gui_blocks::set_menu_blur_radius(config.menu_blur);
}

/// Full HDR's light groups, percent to factors.
#[cfg(feature = "hdr")]
fn light_gains(groups: &melon_settings::options::LightGroups) -> melon_render::LightGains {
    let factor = |percent: u32| percent.nearest_as::<f32>() / 100.0;
    melon_render::LightGains {
        sky: factor(groups.sky),
        celestial: factor(groups.celestial),
        block: factor(groups.block),
        glow: factor(groups.glow),
        particles: factor(groups.particles),
    }
}

/// The work a method without a sample count puts in at `level`.
fn quality(level: AntiAliasingLevel) -> melon_render::aa::Quality {
    use melon_render::aa::Quality;
    match level {
        AntiAliasingLevel::X2 => Quality::Low,
        AntiAliasingLevel::X4 => Quality::Medium,
        AntiAliasingLevel::X8 | AntiAliasingLevel::X16 => Quality::High,
    }
}

/// The renderer's anti-aliasing for `config`'s method and level.
fn antialiasing(config: &Config) -> melon_render::aa::Method {
    use melon_render::aa::{Method, Samples};
    let samples = match config.anti_aliasing_level {
        AntiAliasingLevel::X2 => Samples::X2,
        AntiAliasingLevel::X4 => Samples::X4,
        AntiAliasingLevel::X8 => Samples::X8,
        AntiAliasingLevel::X16 => Samples::X16,
    };
    match config.anti_aliasing {
        AntiAliasing::Off => Method::Off,
        AntiAliasing::Fxaa => Method::Fxaa(quality(config.anti_aliasing_level)),
        AntiAliasing::Taa => Method::Taa(quality(config.anti_aliasing_level)),
        AntiAliasing::Msaa => Method::Msaa(samples),
        AntiAliasing::Ssaa => Method::Ssaa(samples),
    }
}
