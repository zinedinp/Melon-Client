//! Vanilla `VideoSettingsScreen`, cut to the options Melon has.

use crate::screen::{ConfigChange, ScreenContext};
use crate::screens::options::{
    biome_blend_label, entity_distance_label, gamma_label, on_off_label, percent_label,
    render_distance_label, simulation_distance_label, value_label,
};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use melon_assets::i18n::Lang;
use melon_core::cycle::Cycle;
use melon_settings::options::Toggle;
use melon_settings::options::{self, Config, GraphicsPreset, InactivityFpsLimit};
use miraculix::cast::Cast;

/// The accessibility sliders' steps: 1% each, as `UnitDouble` shows them.
const EFFECT_STEPS: u32 = 100;

/// `entityDistanceScaling`'s `IntRange(2, 20)` of quarter steps.
const ENTITY_QUARTERS: (u32, u32) = (2, 20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoOption {
    Fullscreen,
    Vsync,
    MaxFps,
    InactivityFpsLimit,
    Brightness,
    /// `Options.preferredGraphicsBackend` (26.4), greyed out: Melon takes
    /// the API at start (`--api`, from the launcher).
    GraphicsApi,
    GraphicsPreset,
    RenderDistance,
    SimulationDistance,
    BiomeBlend,
    SmoothLighting,
    CutoutLeaves,
    Clouds,
    Particles,
    EntityShadows,
    CloudRange,
    WeatherRadius,
    /// `Options.improvedFog` (26.4).
    ImprovedFog,
    /// `Options.improvedTransparency`: in Melon only the clouds Improved Fog
    /// blends in with it (`CLOUDS_IN_FOG`).
    ImprovedTransparency,
    /// How the world's edges are smoothed (Melon's own), where vanilla has
    /// `Options.textureFiltering`.
    AntiAliasing,
    /// Its level, shown as a multiplier as `Options.maxAnisotropyBit` is the
    /// filtering's: greyed out while the method has none.
    AntiAliasingLevel,
    /// Vanilla's order-independent transparency under its own button
    /// (Melon's own): no preset turns it on.
    Oit,
    EntityDistance,
    /// `Options.menuBackgroundBlurriness`.
    MenuBlur,
    FrustumCulling,
    CaveCulling,
    GuiScale,
    Vignette,
    AttackIndicator,
    DistortionEffects,
    FovEffects,
    DamageTilt,
}

/// The sections, each a header and its options, two to a row.
static SECTIONS: [Section<VideoOption>; 3] = [
    Section {
        header: Some("options.video.display.header"),
        options: &[
            VideoOption::Fullscreen,
            VideoOption::Vsync,
            VideoOption::MaxFps,
            VideoOption::InactivityFpsLimit,
            VideoOption::Brightness,
            VideoOption::GraphicsApi,
        ],
    },
    Section {
        header: Some("options.video.quality.header"),
        options: &[
            VideoOption::GraphicsPreset,
            VideoOption::BiomeBlend,
            VideoOption::RenderDistance,
            VideoOption::SimulationDistance,
            VideoOption::SmoothLighting,
            VideoOption::Clouds,
            VideoOption::Particles,
            VideoOption::EntityShadows,
            VideoOption::CloudRange,
            VideoOption::CutoutLeaves,
            VideoOption::WeatherRadius,
            VideoOption::ImprovedFog,
            VideoOption::ImprovedTransparency,
            VideoOption::AntiAliasing,
            VideoOption::AntiAliasingLevel,
            VideoOption::Oit,
            VideoOption::EntityDistance,
            VideoOption::MenuBlur,
            VideoOption::FrustumCulling,
            VideoOption::CaveCulling,
        ],
    },
    Section {
        header: Some("options.video.interface.header"),
        options: &[
            VideoOption::GuiScale,
            VideoOption::Vignette,
            VideoOption::AttackIndicator,
            VideoOption::DistortionEffects,
            VideoOption::FovEffects,
            VideoOption::DamageTilt,
        ],
    },
];

impl VideoOption {
    /// A slider's step count and current step, `None` for buttons.
    fn steps(self, config: &Config) -> Option<(u32, u32)> {
        Some(match self {
            Self::GraphicsPreset => (
                GraphicsPreset::ALL.len().wrapping_as::<u32>() - 1,
                (GraphicsPreset::ALL
                    .iter()
                    .position(|&p| p == config.graphics_preset)
                    .unwrap_or(0))
                .wrapping_as::<u32>(),
            ),
            Self::BiomeBlend => {
                let (min, max) = options::BIOME_BLEND_RANGE;
                (
                    u32::from(max - min),
                    u32::from(config.biome_blend.clamp(min, max) - min),
                )
            }
            Self::DistortionEffects => (
                EFFECT_STEPS,
                (config.screen_effect_scale * f64::from(EFFECT_STEPS))
                    .round()
                    .saturating_as::<u32>(),
            ),
            Self::FovEffects => (
                EFFECT_STEPS,
                (config.fov_effect_scale * f64::from(EFFECT_STEPS))
                    .round()
                    .saturating_as::<u32>(),
            ),
            Self::DamageTilt => (
                EFFECT_STEPS,
                (config.damage_tilt_strength * f64::from(EFFECT_STEPS))
                    .round()
                    .saturating_as::<u32>(),
            ),
            Self::RenderDistance => {
                let (min, max) = config.render_distance_range();
                (
                    u32::from(max - min),
                    u32::from(config.render_distance - min),
                )
            }
            Self::SimulationDistance => {
                let (min, max) = options::SIMULATION_DISTANCE_RANGE;
                (
                    u32::from(max - min),
                    u32::from(config.simulation_distance - min),
                )
            }
            Self::EntityDistance => (
                ENTITY_QUARTERS.1 - ENTITY_QUARTERS.0,
                ((config.cull.entity_distance * 4.0)
                    .round()
                    .saturating_as::<u32>())
                .saturating_sub(ENTITY_QUARTERS.0),
            ),
            Self::MaxFps => {
                let (min, max) = options::MAX_FPS_RANGE;
                (
                    (max - min) / options::MAX_FPS_STEP,
                    (config.max_fps - min) / options::MAX_FPS_STEP,
                )
            }
            Self::Brightness => (
                options::GAMMA_STEPS,
                (config.gamma * f64::from(options::GAMMA_STEPS))
                    .round()
                    .saturating_as::<u32>(),
            ),
            Self::CloudRange => {
                let (min, max) = config.cloud_range_range();
                (
                    u32::from(max - min),
                    u32::from(config.cloud_range.clamp(min, max) - min),
                )
            }
            Self::MenuBlur => {
                let (min, max) = options::MENU_BLUR_RANGE;
                (u32::from(max - min), u32::from(config.menu_blur - min))
            }
            Self::WeatherRadius => {
                let (min, max) = options::WEATHER_RADIUS_RANGE;
                (
                    u32::from(max - min),
                    u32::from(config.weather_radius.clamp(min, max) - min),
                )
            }
            _ => return None,
        })
    }

    fn apply_step(self, config: &mut Config, step: u32) {
        if self.in_preset() {
            config.graphics_preset = GraphicsPreset::Custom;
        }
        match self {
            Self::GraphicsPreset => {
                let preset =
                    GraphicsPreset::ALL[(step as usize).min(GraphicsPreset::ALL.len() - 1)];
                preset.apply(config);
                config.graphics_preset = preset;
            }
            Self::BiomeBlend => {
                config.biome_blend = options::BIOME_BLEND_RANGE.0 + step.wrapping_as::<u8>();
            }
            Self::DistortionEffects => {
                config.screen_effect_scale = f64::from(step) / f64::from(EFFECT_STEPS);
            }
            Self::FovEffects => {
                config.fov_effect_scale = f64::from(step) / f64::from(EFFECT_STEPS);
            }
            Self::DamageTilt => {
                config.damage_tilt_strength = f64::from(step) / f64::from(EFFECT_STEPS);
            }
            Self::RenderDistance => {
                config.render_distance =
                    config.render_distance_range().0 + step.wrapping_as::<u8>();
            }
            Self::SimulationDistance => {
                config.simulation_distance =
                    options::SIMULATION_DISTANCE_RANGE.0 + step.wrapping_as::<u8>();
            }
            Self::EntityDistance => {
                config.cull.entity_distance = (step + ENTITY_QUARTERS.0).nearest_as::<f32>() / 4.0;
            }
            Self::MaxFps => {
                config.max_fps = options::MAX_FPS_RANGE.0 + step * options::MAX_FPS_STEP;
            }
            Self::Brightness => {
                config.gamma = f64::from(step) / f64::from(options::GAMMA_STEPS);
            }
            Self::CloudRange => {
                config.cloud_range = config.cloud_range_range().0 + step.wrapping_as::<u16>();
            }
            Self::WeatherRadius => {
                config.weather_radius = options::WEATHER_RADIUS_RANGE.0 + step.wrapping_as::<u8>();
            }
            Self::MenuBlur => {
                config.menu_blur = options::MENU_BLUR_RANGE.0 + step.wrapping_as::<u8>();
            }
            _ => {}
        }
    }

    /// Clicks a button option: toggles or cycles it.
    fn apply_press(self, config: &mut Config, max_gui_scale: u8) {
        if self.in_preset() {
            config.graphics_preset = GraphicsPreset::Custom;
        }
        match self {
            Self::SmoothLighting => config.toggles.flip(Toggle::SmoothLighting),
            Self::CutoutLeaves => config.toggles.flip(Toggle::CutoutLeaves),
            Self::ImprovedFog => config.toggles.flip(Toggle::ImprovedFog),
            Self::ImprovedTransparency => config.toggles.flip(Toggle::ImprovedTransparency),
            Self::Oit => config.toggles.flip(Toggle::Oit),
            Self::AntiAliasing => {
                config.anti_aliasing = config.anti_aliasing.next();
                // The level stays one the new method has.
                config.anti_aliasing_level = config
                    .anti_aliasing_level
                    .within(config.anti_aliasing.levels());
            }
            Self::AntiAliasingLevel => {
                config.anti_aliasing_level = config
                    .anti_aliasing_level
                    .next_of(config.anti_aliasing.levels());
            }
            Self::Vignette => config.toggles.flip(Toggle::Vignette),
            Self::AttackIndicator => config.attack_indicator = config.attack_indicator.next(),
            Self::Fullscreen => config.toggles.flip(Toggle::Fullscreen),
            Self::Vsync => config.toggles.flip(Toggle::Vsync),
            Self::InactivityFpsLimit => {
                config.inactivity_fps_limit = config.inactivity_fps_limit.next();
            }
            Self::FrustumCulling => config.cull.frustum = !config.cull.frustum,
            Self::CaveCulling => config.cull.occlusion = !config.cull.occlusion,
            Self::Clouds => config.clouds = config.clouds.next(),
            Self::Particles => config.particles = config.particles.next(),
            Self::EntityShadows => config.toggles.flip(Toggle::EntityShadows),
            Self::GuiScale => {
                config.gui_scale = if config.gui_scale >= max_gui_scale {
                    0
                } else {
                    config.gui_scale + 1
                };
            }
            _ => {}
        }
    }

    /// Whether changing it by hand makes the preset Custom.
    fn in_preset(self) -> bool {
        matches!(
            self,
            Self::RenderDistance
                | Self::SimulationDistance
                | Self::BiomeBlend
                | Self::SmoothLighting
                | Self::CutoutLeaves
                | Self::Clouds
                | Self::Particles
                | Self::EntityShadows
                | Self::CloudRange
                | Self::WeatherRadius
                | Self::ImprovedFog
                | Self::ImprovedTransparency
                | Self::EntityDistance
                | Self::MenuBlur
        )
    }

    /// An on/off option's caption key and toggle.
    const fn toggle(self) -> Option<(&'static str, Toggle)> {
        Some(match self {
            Self::Fullscreen => ("options.fullscreen", Toggle::Fullscreen),
            Self::Vsync => ("options.vsync", Toggle::Vsync),
            Self::SmoothLighting => ("options.ao", Toggle::SmoothLighting),
            Self::CutoutLeaves => ("options.cutoutLeaves", Toggle::CutoutLeaves),
            Self::ImprovedFog => ("options.improvedFog", Toggle::ImprovedFog),
            Self::ImprovedTransparency => {
                ("options.improvedTransparency", Toggle::ImprovedTransparency)
            }
            Self::Oit => ("melon.options.oit", Toggle::Oit),
            Self::EntityShadows => ("options.entityShadows", Toggle::EntityShadows),
            Self::Vignette => ("options.vignette", Toggle::Vignette),
            _ => return None,
        })
    }

    /// The caption functions of `Options`.
    fn caption(self, config: &Config, lang: &Lang) -> String {
        match self {
            Self::Fullscreen
            | Self::Vsync
            | Self::SmoothLighting
            | Self::CutoutLeaves
            | Self::ImprovedFog
            | Self::ImprovedTransparency
            | Self::Oit
            | Self::EntityShadows
            | Self::Vignette => self.toggle().map_or_else(String::new, |(key, toggle)| {
                on_off_label(lang, key, config.toggles.on(toggle))
            }),
            Self::MaxFps => {
                let value = match config.framerate_limit() {
                    Some(fps) => lang.format("options.framerate", &[&fps.to_string()]),
                    None => lang.get("options.framerateLimit.max").to_owned(),
                };
                value_label(lang, "options.framerateLimit", &value)
            }
            Self::InactivityFpsLimit => value_label(
                lang,
                "options.inactivityFpsLimit",
                lang.get(config.inactivity_fps_limit.key()),
            ),
            Self::AntiAliasing => value_label(
                lang,
                "melon.options.antiAliasing",
                lang.get(config.anti_aliasing.key()),
            ),
            Self::AntiAliasingLevel => anti_aliasing_level_label(lang, config),
            Self::Brightness => gamma_label(lang, config.gamma),
            // Without the screen context: the running API is in `label_in`.
            Self::GraphicsApi => lang.get("options.graphicsApi").to_owned(),
            Self::GraphicsPreset => value_label(
                lang,
                "options.graphics.preset",
                lang.get(config.graphics_preset.key()),
            ),
            Self::Clouds => value_label(
                lang,
                "options.renderClouds",
                lang.get(config.clouds.caption_key()),
            ),
            Self::Particles => value_label(
                lang,
                "options.particles",
                lang.get(config.particles.caption_key()),
            ),
            Self::CloudRange => {
                let value = lang.format("options.chunks", &[&config.cloud_range.to_string()]);
                value_label(lang, "options.renderCloudsDistance", &value)
            }
            Self::WeatherRadius => {
                let value = lang.format("options.blocks", &[&config.weather_radius.to_string()]);
                value_label(lang, "options.weatherRadius", &value)
            }
            Self::MenuBlur => {
                let caption = "options.accessibility.menu_background_blurriness";
                match config.menu_blur {
                    0 => on_off_label(lang, caption, false),
                    n => value_label(lang, caption, &n.to_string()),
                }
            }
            Self::BiomeBlend => biome_blend_label(lang, config.biome_blend),
            Self::AttackIndicator => value_label(
                lang,
                "options.attackIndicator",
                lang.get(config.attack_indicator.caption_key()),
            ),
            Self::DistortionEffects => percent_label(
                lang,
                "options.screenEffectScale",
                config.screen_effect_scale,
            ),
            Self::FovEffects => {
                percent_label(lang, "options.fovEffectScale", config.fov_effect_scale)
            }
            Self::DamageTilt => percent_label(
                lang,
                "options.damageTiltStrength",
                config.damage_tilt_strength,
            ),
            Self::RenderDistance => render_distance_label(lang, config.render_distance),
            Self::SimulationDistance => simulation_distance_label(lang, config.simulation_distance),
            Self::EntityDistance => entity_distance_label(lang, config.cull.entity_distance),
            Self::FrustumCulling => {
                on_off_label(lang, "melon.options.frustumCulling", config.cull.frustum)
            }
            Self::CaveCulling => {
                on_off_label(lang, "melon.options.caveCulling", config.cull.occlusion)
            }
            Self::GuiScale => {
                let scale = match config.gui_scale {
                    0 => lang.get("options.guiScale.auto").to_owned(),
                    n => n.to_string(),
                };
                value_label(lang, "options.guiScale", &scale)
            }
        }
    }
}

impl OptionEntry for VideoOption {
    fn slider(self, config: &Config) -> Option<(u32, u32)> {
        self.steps(config)
    }

    fn set_step(self, step: u32) -> ConfigChange {
        Box::new(move |config| self.apply_step(config, step))
    }

    fn press(self, ctx: &ScreenContext) -> ConfigChange {
        let max_gui_scale = ctx.scale.max_scale();
        Box::new(move |config| self.apply_press(config, max_gui_scale))
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        self.caption(config, lang)
    }

    fn label_in(self, ctx: &ScreenContext) -> String {
        match self {
            Self::GraphicsApi => {
                value_label(ctx.lang, "options.graphicsApi", ctx.graphics_api.name())
            }
            _ => self.caption(ctx.config, ctx.lang),
        }
    }

    /// The Graphics API is the launcher's: Melon can't switch it while it runs.
    fn enabled(self) -> bool {
        self != Self::GraphicsApi
    }

    fn available(self, config: &Config) -> bool {
        match self {
            Self::AntiAliasingLevel => !config.anti_aliasing.levels().is_empty(),
            _ => true,
        }
    }

    fn wide(self) -> bool {
        self == Self::GraphicsPreset
    }

    fn tooltip(self, config: &Config) -> Option<&'static str> {
        match self {
            Self::GraphicsPreset => Some("options.graphics.preset.tooltip"),
            Self::Vsync => Some("melon.options.vsync.tooltip"),
            Self::Vignette => Some("options.vignette.tooltip"),
            Self::CutoutLeaves => Some("options.cutoutLeaves.tooltip"),
            Self::DistortionEffects => Some("options.screenEffectScale.tooltip"),
            Self::FovEffects => Some("options.fovEffectScale.tooltip"),
            Self::DamageTilt => Some("options.damageTiltStrength.tooltip"),
            Self::WeatherRadius => Some("options.weatherRadius.tooltip"),
            Self::MenuBlur => Some("options.accessibility.menu_background_blurriness.tooltip"),
            Self::ImprovedFog => Some("options.improvedFog.tooltip"),
            Self::ImprovedTransparency => Some("melon.options.improvedTransparency.tooltip"),
            Self::Oit => Some("melon.options.oit.tooltip"),
            Self::AntiAliasing => Some(config.anti_aliasing.tooltip_key()),
            Self::AntiAliasingLevel => Some("melon.options.antiAliasingLevel.tooltip"),
            Self::GraphicsApi => Some("melon.options.graphicsApi.tooltip"),
            Self::InactivityFpsLimit => Some(match config.inactivity_fps_limit {
                InactivityFpsLimit::Minimized => "options.inactivityFpsLimit.minimized.tooltip",
                InactivityFpsLimit::Afk => "options.inactivityFpsLimit.afk.tooltip",
            }),
            _ => None,
        }
    }
}

/// The anti-aliasing's level as a multiplier ("4x"), the way vanilla
/// captions `Options.maxAnisotropyBit`.
fn anti_aliasing_level_label(lang: &Lang, config: &Config) -> String {
    let level = config.anti_aliasing_level.count().to_string();
    value_label(
        lang,
        "melon.options.antiAliasingLevel",
        &lang.format("options.multiplier", &[&level]),
    )
}

/// `VideoSettingsScreen`.
pub(crate) fn video_settings_screen(ctx: &ScreenContext) -> OptionsSubScreen<VideoOption> {
    OptionsSubScreen::new("options.videoTitle", &SECTIONS, ctx)
}
