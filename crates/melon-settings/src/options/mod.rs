//! Vanilla `options.txt`: `key:value` lines next to `assets/`

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::input::{self, Action, InputBind, InputSettings};
use melon_assets::i18n::languages::Language;
use melon_audio::music::{MusicFrequency, MusicToast};
use melon_audio::source::{SoundSource, Volumes};
use melon_core::cycle::Cycle;
use melon_core::flags;
use melon_core::flags::Flags;
use melon_world::clouds::CloudStatus;
use melon_world::culling::CullSettings;
use melon_world::entity::player::{Arm, PlayerModelPart, ShownParts};

mod chat;
mod choices;
mod friends;
mod hdr;
mod keys;
mod shaderpack;
#[cfg(test)]
mod tests;
mod toasts;

pub use chat::*;
pub use choices::*;
pub use friends::*;
pub use hdr::*;
use keys::{KEYS, flag, unit};
pub use melon_world::level::ChunkBuilder;
pub use melon_world::particle::ParticleStatus;
pub use shaderpack::*;
pub use toasts::*;

flags! {
    /// `Options`' on/off video, sound and accessibility options.
    pub enum Toggle {
        /// `Options.ambientOcclusion`, "Smooth Lighting".
        SmoothLighting = "ao", on;
        /// `Options.cutoutLeaves`, "See-Through Leaves".
        CutoutLeaves = "cutoutLeaves", on;
        /// `Options.improvedFog` (26.4): the terrain's fog fades into the
        /// sky behind it, not into the fog's colour.
        ImprovedFog = "improvedFog", on;
        /// The world's distance fog: the atmosphere's and the render
        /// distance's, for the game and a shader pack's `fogStart`/`fogEnd`
        /// (Melon's own option). Water, lava, powder snow, blindness and
        /// darkness fog stay.
        Fog = "melon.fog", on;
        /// `Options.improvedTransparency`: kept and set by the presets as
        /// vanilla's is, for the clouds Improved Fog fades into with it
        /// (`CLOUDS_IN_FOG`). Vanilla's order-independent transparency is
        /// [`Self::Oit`], which no preset turns on.
        ImprovedTransparency = "improvedTransparency", off;
        /// The translucent terrain, the blended particles and the weather
        /// drawn order-independently (vanilla 26.4's depth bins under
        /// `improvedTransparency`, `melon_render`'s `pass::oit`; Melon's own
        /// option). Off in every preset: it costs GPU time.
        Oit = "melon.oit", off;
        /// `Options.vignette`: the darkened screen edges.
        Vignette = "vignette", on;
        /// `Options.hideLightningFlash` ("Hide Sky Flashes").
        HideLightningFlash = "hideLightningFlashes", off;
        /// `Options.fullscreen` (borderless, on the current monitor).
        Fullscreen = "fullscreen", off;
        /// `Options.enableVsync`: present at the display's refresh rate.
        Vsync = "enableVsync", on;
        /// `Options.pauseOnLostFocus` (F3 + P): the pause menu opens when the
        /// window loses the focus.
        PauseOnLostFocus = "pauseOnLostFocus", on;
        /// `Options.showSubtitles` ("Closed Captions").
        ShowSubtitles = "showSubtitles", off;
        /// `Options.directionalAudio`.
        DirectionalAudio = "directionalAudio", off;
        /// `Options.bobView` ("View Bobbing"): the view sways while walking.
        BobView = "bobView", on;
        /// `Options.highContrastBlockOutline`: the block outline in cyan over a
        /// wide black one.
        HighContrastBlockOutline = "highContrastBlockOutline", off;
        /// `Options.hideSplashTexts`: the title screen without its yellow text.
        HideSplashTexts = "hideSplashTexts", off;
        /// `Options.darkMojangStudiosBackground`: only kept, Melon has no Mojang screen.
        DarkMojangStudiosBackground = "darkMojangStudiosBackground", off;
        /// `Options.narratorHotkey`: only kept, Melon has no narrator.
        NarratorHotkey = "narratorHotkey", on;
        /// `Options.rotateWithMinecart`: only kept, Melon lacks the Minecart
        /// Improvements it belongs to.
        RotateWithMinecart = "rotateWithMinecart", off;
        /// `Options.entityShadows`.
        EntityShadows = "entityShadows", on;
        /// Chat messages signed with the account's chat key (Melon's own).
        ChatSigning = "melon.chatSigning", off;
        /// `Options.inGameNotification`: friend toasts while in a world.
        InGameNotification = "inGameNotification", off;
        /// `Options.operatorItemsTab`.
        OperatorItemsTab = "operatorItemsTab", off;
        /// The render distance goes past vanilla's 32 chunks, to
        /// [`UNLOCKED_RENDER_DISTANCE_MAX`] (Melon's own).
        UnlockRenderDistance = "melon.unlockRenderDistance", off;
    }
}

/// `Options.fov`'s range and default, in degrees.
pub const FOV_RANGE: (u8, u8) = (30, 110);
pub const FOV_DEFAULT: u8 = 70;
/// `Options.renderDistance` (the 64-bit Java range) and default, in chunks.
pub const RENDER_DISTANCE_RANGE: (u8, u8) = (2, 32);
/// The render distance with [`Toggle::UnlockRenderDistance`]: as far as Pumpkin's view goes.
pub const UNLOCKED_RENDER_DISTANCE_MAX: u8 = 128;
pub(crate) const RENDER_DISTANCE_DEFAULT: u8 = 12;
/// `Options.simulationDistance` (the 64-bit Java range) and default.
pub const SIMULATION_DISTANCE_RANGE: (u8, u8) = (5, 32);
pub(crate) const SIMULATION_DISTANCE_DEFAULT: u8 = 12;
/// `Options.entityDistanceScaling`: `0.5..=5.0` in quarter steps.
pub(crate) const ENTITY_DISTANCE_RANGE: (f32, f32) = (0.5, 5.0);
/// `Options.framerateLimit`.
pub const MAX_FPS_RANGE: (u32, u32) = (10, 260);
pub const MAX_FPS_STEP: u32 = 10;
pub(crate) const MAX_FPS_DEFAULT: u32 = 120;
/// `Options.gamma`: Moody `0`, Default `0.5`, Bright `1`.
pub(crate) const GAMMA_DEFAULT: f64 = 0.5;
/// `Options.biomeBlendRadius`: `0` is off, `7` blends 15x15 blocks.
pub const BIOME_BLEND_RANGE: (u8, u8) = (0, 7);
pub use melon_world::block_tint::BIOME_BLEND_DEFAULT;
/// `Options.cloudRange` in chunks.
pub const CLOUD_RANGE_RANGE: (u16, u16) = (2, 128);
/// The cloud range with [`Toggle::UnlockRenderDistance`]: twice vanilla's,
/// short of its 4:1 to the render distance, as the mesh grows with its square.
pub const UNLOCKED_CLOUD_RANGE_MAX: u16 = 256;
pub(crate) const CLOUD_RANGE_DEFAULT: u16 = 128;
/// `Options.weatherRadius` in blocks.
pub const WEATHER_RADIUS_RANGE: (u8, u8) = (3, 10);
pub(crate) const WEATHER_RADIUS_DEFAULT: u8 = 10;
/// [`Config::fog_start`]: vanilla's, then 10% to 90% of the render distance.
pub const FOG_START_RANGE: (u8, u8) = (0, 9);
/// `Options.menuBackgroundBlurriness`: the box width in pixels, `0` is off.
pub const MENU_BLUR_RANGE: (u8, u8) = (0, 10);
pub(crate) const MENU_BLUR_DEFAULT: u8 = 5;
/// Slider steps for `Options.gamma` (`UnitDouble` shown as 0..=100).
pub const GAMMA_STEPS: u32 = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The on/off options.
    pub toggles: Flags<Toggle>,
    pub lang: Language,
    /// Vertical field of view, degrees.
    pub fov: u8,
    /// Chunks: how far terrain is asked for and drawn.
    pub render_distance: u8,
    /// Chunks: how far the integrated server ticks the world around the player.
    pub simulation_distance: u8,
    /// Which culling runs, and how far entities are drawn.
    pub cull: CullSettings,
    /// `Options.graphicsPreset`: what last set the quality options.
    pub graphics_preset: GraphicsPreset,
    /// `Options.prioritizeChunkUpdates`.
    pub chunk_builder: ChunkBuilder,
    /// `Options.biomeBlendRadius`.
    pub biome_blend: u8,
    /// `Options.renderClouds`.
    pub clouds: CloudStatus,
    /// `Options.cloudRange`, in chunks.
    pub cloud_range: u16,
    /// `Options.weatherRadius`, in blocks.
    pub weather_radius: u8,
    /// Where the render distance's fog begins, in tenths of it; `0` is
    /// vanilla's (Melon's own option).
    pub fog_start: u8,
    /// `Options.screenEffectScale` ("Distortion Effects").
    pub screen_effect_scale: f64,
    /// `Options.fovEffectScale` ("FOV Effects").
    pub fov_effect_scale: f64,
    /// `Options.damageTiltStrength` ("Damage Tilt").
    pub damage_tilt_strength: f64,
    /// `Options.darknessEffectScale` ("Darkness Pulsing").
    pub darkness_effect_scale: f64,
    /// `Options.menuBackgroundBlurriness`.
    pub menu_blur: u8,
    /// `Options.panoramaSpeed` ("Panorama Scroll Speed").
    pub panorama_speed: f64,
    /// `Options.glintSpeed`.
    pub glint_speed: f64,
    /// `Options.glintStrength`.
    pub glint_strength: f64,
    /// `Options.guiScale`: `0` is Auto, the largest scale that fits.
    pub gui_scale: u8,
    /// `Options.debugGuiScale`: the F3 overlay's own GUI scale, `-1` the
    /// game's, `0` half the largest.
    pub debug_gui_scale: i32,
    /// How frames are presented; anything but `Auto` overrides `vsync`.
    pub present_mode: PresentMode,
    /// How the world's edges are smoothed, and how much work that puts in.
    pub anti_aliasing: AntiAliasing,
    pub anti_aliasing_quality: AntiAliasingQuality,
    /// The HDR output (Melon's own).
    pub hdr: HdrSettings,
    /// `Options.framerateLimit`; [`MAX_FPS_RANGE`]'s top is unlimited.
    pub max_fps: u32,
    pub inactivity_fps_limit: InactivityFpsLimit,
    /// `Options.gamma`: world brightness, `0` Moody .. `0.5` Default .. `1` Bright.
    pub gamma: f64,
    pub chat: ChatSettings,
    /// `Options.soundSourceVolumes`, the sliders of Music & Sound Options.
    pub sound_volumes: Volumes,
    /// `Options.soundDevice`.
    pub sound_device: String,
    /// The output's speakers (Melon's own).
    pub speaker_layout: SpeakerLayout,
    /// The shader pack (Melon's own).
    pub shader_pack: ShaderPackSettings,
    pub music_frequency: MusicFrequency,
    pub music_toast: MusicToast,
    /// Which toasts show (Melon's own).
    pub toasts: ToastSetting,
    /// `Options.notificationDisplayTime`: how long toasts stay, as a multiplier.
    pub notification_display_time: f64,
    /// `Options.tutorialStep`.
    pub tutorial_step: TutorialStep,
    /// `Options.joinedFirstServer`: the Other Players hint was shown.
    pub joined_first_server: bool,
    /// `Options.sharePresence`.
    pub share_presence: PresenceSharing,
    /// Mouse, toggles, sprint window and key binds.
    pub input: InputSettings,
    /// `Options.modelParts` (Skin Customization).
    pub model_parts: ShownParts,
    /// `Options.mainHand`.
    pub main_hand: Arm,
    /// `Options.attackIndicator`.
    pub attack_indicator: AttackIndicator,
    /// `Options.particles`: how many particles show.
    pub particles: ParticleStatus,
    /// `Options.resourcePacks`.
    pub resource_packs: Vec<String>,
    /// `Options.incompatibleResourcePacks`.
    pub incompatible_resource_packs: Vec<String>,
}

impl Config {
    /// The framerate limit, `None` for unlimited.
    #[must_use]
    pub fn framerate_limit(&self) -> Option<u32> {
        (self.max_fps < MAX_FPS_RANGE.1).then_some(self.max_fps)
    }

    /// The render distance's range, unlocked or vanilla's.
    #[must_use]
    pub fn render_distance_range(&self) -> (u8, u8) {
        let (min, max) = RENDER_DISTANCE_RANGE;
        if self.toggles.on(Toggle::UnlockRenderDistance) {
            (min, UNLOCKED_RENDER_DISTANCE_MAX)
        } else {
            (min, max)
        }
    }

    /// The cloud range's bounds: vanilla's, or past them unlocked.
    #[must_use]
    pub fn cloud_range_range(&self) -> (u16, u16) {
        let (min, max) = CLOUD_RANGE_RANGE;
        if self.toggles.on(Toggle::UnlockRenderDistance) {
            (min, UNLOCKED_CLOUD_RANGE_MAX)
        } else {
            (min, max)
        }
    }

    /// Puts the render distance back into [`Self::render_distance_range`]
    /// and the cloud range into [`Self::cloud_range_range`].
    pub fn clamp_render_distance(&mut self) {
        let (min, max) = self.render_distance_range();
        self.render_distance = self.render_distance.clamp(min, max);
        let (min, max) = self.cloud_range_range();
        self.cloud_range = self.cloud_range.clamp(min, max);
    }
}

impl Default for Config {
    /// Vanilla's defaults (`Options.languageCode = "en_us"`).
    fn default() -> Self {
        Self {
            toggles: Flags::default(),
            lang: Language::EnUs,
            fov: FOV_DEFAULT,
            render_distance: RENDER_DISTANCE_DEFAULT,
            simulation_distance: SIMULATION_DISTANCE_DEFAULT,
            cull: CullSettings::default(),
            graphics_preset: GraphicsPreset::Fancy,
            chunk_builder: ChunkBuilder::None,
            biome_blend: BIOME_BLEND_DEFAULT,
            clouds: CloudStatus::Fancy,
            cloud_range: CLOUD_RANGE_DEFAULT,
            weather_radius: WEATHER_RADIUS_DEFAULT,
            fog_start: 0,
            screen_effect_scale: 1.0,
            fov_effect_scale: 1.0,
            damage_tilt_strength: 1.0,
            darkness_effect_scale: 1.0,
            menu_blur: MENU_BLUR_DEFAULT,
            panorama_speed: 1.0,
            glint_speed: 0.5,
            glint_strength: 0.75,
            gui_scale: 0,
            debug_gui_scale: 0,
            present_mode: PresentMode::Auto,
            anti_aliasing: AntiAliasing::Off,
            anti_aliasing_quality: AntiAliasingQuality::Medium,
            hdr: HdrSettings::default(),
            max_fps: MAX_FPS_DEFAULT,
            inactivity_fps_limit: InactivityFpsLimit::Afk,
            gamma: GAMMA_DEFAULT,
            chat: ChatSettings::default(),
            sound_volumes: Volumes::default(),
            sound_device: String::new(),
            speaker_layout: SpeakerLayout::Auto,
            shader_pack: ShaderPackSettings::default(),
            music_frequency: MusicFrequency::Default,
            music_toast: MusicToast::Never,
            toasts: ToastSetting::Restricted,
            notification_display_time: NOTIFICATION_TIME_DEFAULT,
            tutorial_step: TutorialStep::Movement,
            joined_first_server: false,
            share_presence: PresenceSharing::All,
            input: InputSettings::default(),
            model_parts: ShownParts::default(),
            main_hand: Arm::Right,
            attack_indicator: AttackIndicator::Crosshair,
            particles: ParticleStatus::All,
            resource_packs: vec!["vanilla".to_owned()],
            incompatible_resource_packs: Vec::new(),
        }
    }
}

impl Config {
    /// Vanilla puts `options.txt` in the game folder, beside `assets/`.
    fn path(game_dir: &Path) -> PathBuf {
        game_dir.join("options.txt")
    }

    /// Missing file or keys: defaults.
    #[must_use]
    pub fn load(game_dir: &Path) -> Self {
        std::fs::read_to_string(Self::path(game_dir)).map_or_default(|text| Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        let mut config = Self::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once(':')) {
            let value = value.trim();
            if config.toggles.read(name, value)
                || config.chat.toggles.read(name, value)
                || config.input.toggles.read(name, value)
                || config.input.pad.read(name, value)
            {
            } else if let Some(key) = KEYS.iter().find(|key| key.name == name) {
                (key.read)(&mut config, value);
            } else if let Some(source) = name
                .strip_prefix("soundCategory_")
                .and_then(SoundSource::from_name)
            {
                if let Some(volume) = unit(value) {
                    config.sound_volumes.set(source, volume);
                }
            } else if let Some(part) = name
                .strip_prefix("modelPart_")
                .and_then(PlayerModelPart::from_id)
            {
                config.model_parts.set(part, flag(value));
            } else if let Some(action) = name
                .strip_prefix("key_")
                .and_then(Action::from_vanilla_name)
            {
                config.input.binds.set(action, InputBind::parse(value));
            }
        }
        // The toggle may come after `renderDistance`.
        config.clamp_render_distance();
        config
    }

    fn serialize(&self) -> String {
        let mut out = String::new();
        for key in KEYS {
            let _ = writeln!(out, "{}:{}", key.name, (key.write)(self));
        }
        self.toggles.write(&mut out);
        self.chat.toggles.write(&mut out);
        self.input.toggles.write(&mut out);
        self.input.pad.write(&mut out);
        for source in SoundSource::ALL {
            let volume = self.sound_volumes.get(source);
            let _ = writeln!(out, "soundCategory_{}:{volume:?}", source.name());
        }
        for part in PlayerModelPart::ALL {
            let shown = self.model_parts.shows(part);
            let _ = writeln!(out, "modelPart_{}:{shown}", part.id());
        }
        for &action in Action::ALL {
            let _ = writeln!(
                out,
                "key_{}:{}",
                action.vanilla_name(),
                self.input.binds.get(action).name()
            );
        }
        out
    }

    pub fn save(&self, game_dir: &Path) {
        if let Err(e) = std::fs::write(Self::path(game_dir), self.serialize()) {
            melon_base::warn!("options.txt not written: {e:#}");
        }
    }
}

impl Config {
    /// Where the render distance's fog begins as a share of it, `None`
    /// for vanilla's ([`Self::fog_start`]).
    #[must_use]
    pub fn fog_start_share(&self) -> Option<f32> {
        let (min, max) = FOG_START_RANGE;
        (self.fog_start > min).then(|| f32::from(self.fog_start.min(max)) / 10.0)
    }
}
