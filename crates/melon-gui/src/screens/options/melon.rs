//! Melon's own settings, the ones vanilla has no screen for.

use crate::screen::{ConfigChange, ScreenAction, ScreenContext};
use crate::screens::options::{on_off_label, percent_label, value_label};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use melon_assets::i18n::Lang;
use melon_core::cycle::Cycle;
use melon_settings::options::{Config, FOG_START_RANGE, Toggle};
use miraculix::cast::Cast;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MelonOption {
    PresentMode,
    ShaderPacks,
    #[cfg(feature = "hdr")]
    Hdr,
    SpeakerLayout,
    /// Which toasts show: off, all but recipes and tutorial hints, or all.
    Toasts,
    ChatSigning,
    UnlockRenderDistance,
    /// How the world's edges are smoothed, and how much work that puts in.
    AntiAliasing,
    AntiAliasingQuality,
    /// The distance fog on or off.
    Fog,
    /// Where the render distance's fog begins.
    FogStart,
}

static SECTIONS: [Section<MelonOption>; 5] = [
    Section {
        header: Some("melon.options.presentation.header"),
        options: &[
            MelonOption::PresentMode,
            MelonOption::ShaderPacks,
            #[cfg(feature = "hdr")]
            MelonOption::Hdr,
        ],
    },
    Section {
        header: Some("melon.options.video.header"),
        options: &[
            MelonOption::AntiAliasing,
            MelonOption::AntiAliasingQuality,
            MelonOption::UnlockRenderDistance,
            MelonOption::Fog,
            MelonOption::FogStart,
        ],
    },
    Section {
        header: Some("melon.options.audio.header"),
        options: &[MelonOption::SpeakerLayout],
    },
    Section {
        header: Some("melon.options.notifications.header"),
        options: &[MelonOption::Toasts],
    },
    Section {
        header: Some("melon.options.chat.header"),
        options: &[MelonOption::ChatSigning],
    },
];

impl OptionEntry for MelonOption {
    fn press(self, _ctx: &ScreenContext) -> ConfigChange {
        Box::new(move |config| match self {
            Self::PresentMode => config.present_mode = config.present_mode.next(),
            Self::AntiAliasing => config.anti_aliasing = config.anti_aliasing.next(),
            Self::AntiAliasingQuality => {
                config.anti_aliasing_quality = config.anti_aliasing_quality.next();
            }
            Self::SpeakerLayout => config.speaker_layout = config.speaker_layout.next(),
            Self::Toasts => config.toasts = config.toasts.next(),
            Self::ChatSigning => config.toggles.flip(Toggle::ChatSigning),
            Self::Fog => config.toggles.flip(Toggle::Fog),
            Self::UnlockRenderDistance => {
                config.toggles.flip(Toggle::UnlockRenderDistance);
                config.clamp_render_distance();
            }
            #[cfg(feature = "hdr")]
            Self::Hdr => {}
            Self::ShaderPacks | Self::FogStart => {}
        })
    }

    fn slider(self, config: &Config) -> Option<(u32, u32)> {
        let (min, max) = FOG_START_RANGE;
        (self == Self::FogStart).then(|| {
            (
                u32::from(max - min),
                u32::from(config.fog_start.clamp(min, max) - min),
            )
        })
    }

    fn set_step(self, step: u32) -> ConfigChange {
        Box::new(move |config| {
            if self == Self::FogStart {
                config.fog_start = FOG_START_RANGE.0 + step.wrapping_as::<u8>();
            }
        })
    }

    fn open(self, ctx: &ScreenContext) -> Option<ScreenAction> {
        if self == Self::ShaderPacks {
            return Some(ScreenAction::open(
                super::shaderpacks::ShaderPacksScreen::new(ctx),
            ));
        }
        #[cfg(feature = "hdr")]
        if self == Self::Hdr {
            return Some(ScreenAction::open(super::hdr::hdr_settings_screen(ctx)));
        }
        #[cfg(not(feature = "hdr"))]
        let _ = (self, ctx);
        None
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        match self {
            #[cfg(feature = "hdr")]
            Self::Hdr => lang.get("melon.options.hdr.title").to_owned(),
            Self::ShaderPacks => lang.get("melon.shaderPacks.button").to_owned(),
            Self::PresentMode => value_label(
                lang,
                "melon.options.presentMode",
                lang.get(config.present_mode.key()),
            ),
            Self::AntiAliasing => value_label(
                lang,
                "melon.options.antiAliasing",
                lang.get(config.anti_aliasing.key()),
            ),
            Self::AntiAliasingQuality => value_label(
                lang,
                "melon.options.antiAliasingQuality",
                lang.get(config.anti_aliasing_quality.key()),
            ),
            Self::SpeakerLayout => value_label(
                lang,
                "melon.options.speakerLayout",
                lang.get(config.speaker_layout.key()),
            ),
            Self::Toasts => {
                value_label(lang, "melon.options.toasts", lang.get(config.toasts.key()))
            }
            Self::ChatSigning => on_off_label(
                lang,
                "melon.options.chatSigning",
                config.toggles.on(Toggle::ChatSigning),
            ),
            Self::UnlockRenderDistance => on_off_label(
                lang,
                "melon.options.unlockRenderDistance",
                config.toggles.on(Toggle::UnlockRenderDistance),
            ),
            Self::Fog => on_off_label(lang, "melon.options.fog", config.toggles.on(Toggle::Fog)),
            Self::FogStart => fog_start_label(lang, config),
        }
    }

    fn tooltip(self, config: &Config) -> Option<&'static str> {
        match self {
            Self::PresentMode => Some(config.present_mode.tooltip_key()),
            Self::AntiAliasing => Some(config.anti_aliasing.tooltip_key()),
            Self::AntiAliasingQuality => Some("melon.options.antiAliasingQuality.tooltip"),
            Self::SpeakerLayout => Some("melon.options.speakerLayout.tooltip"),
            Self::Toasts => Some("melon.options.toasts.tooltip"),
            Self::ChatSigning => Some("melon.options.chatSigning.tooltip"),
            Self::UnlockRenderDistance => Some("melon.options.unlockRenderDistance.tooltip"),
            Self::ShaderPacks => Some("melon.shaderPacks.tooltip"),
            Self::Fog => Some("melon.options.fog.tooltip"),
            Self::FogStart => Some("melon.options.fogStart.tooltip"),
            #[cfg(feature = "hdr")]
            Self::Hdr => Some("melon.options.hdr.tooltip"),
        }
    }
}

/// "Fog Start: 50%", or vanilla's.
fn fog_start_label(lang: &Lang, config: &Config) -> String {
    const CAPTION: &str = "melon.options.fogStart";
    match config.fog_start_share() {
        Some(share) => percent_label(lang, CAPTION, f64::from(share)),
        None => value_label(lang, CAPTION, lang.get("melon.options.fogStart.vanilla")),
    }
}

/// Melon's settings screen.
pub(crate) fn melon_settings_screen(ctx: &ScreenContext) -> OptionsSubScreen<MelonOption> {
    OptionsSubScreen::new("melon.options.title", &SECTIONS, ctx)
}
