//! Melon's own settings, the ones vanilla has no screen for.

use crate::screen::{ConfigChange, ScreenAction, ScreenContext};
use crate::screens::options::value_label;
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use melon_assets::i18n::Lang;
use melon_core::cycle::Cycle;
use melon_settings::options::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MelonOption {
    PresentMode,
    ShaderPacks,
    #[cfg(feature = "hdr")]
    Hdr,
    SpeakerLayout,
}

static SECTIONS: [Section<MelonOption>; 2] = [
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
        header: Some("melon.options.audio.header"),
        options: &[MelonOption::SpeakerLayout],
    },
];

impl OptionEntry for MelonOption {
    fn press(self, _ctx: &ScreenContext) -> ConfigChange {
        Box::new(move |config| match self {
            Self::PresentMode => config.present_mode = config.present_mode.next(),
            Self::SpeakerLayout => config.speaker_layout = config.speaker_layout.next(),
            #[cfg(feature = "hdr")]
            Self::Hdr => {}
            Self::ShaderPacks => {}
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
            Self::SpeakerLayout => value_label(
                lang,
                "melon.options.speakerLayout",
                lang.get(config.speaker_layout.key()),
            ),
        }
    }

    fn tooltip(self, config: &Config) -> Option<&'static str> {
        match self {
            Self::PresentMode => Some(config.present_mode.tooltip_key()),
            Self::SpeakerLayout => Some("melon.options.speakerLayout.tooltip"),
            Self::ShaderPacks => Some("melon.shaderPacks.tooltip"),
            #[cfg(feature = "hdr")]
            Self::Hdr => Some("melon.options.hdr.tooltip"),
        }
    }
}

/// Melon's settings screen.
pub(crate) fn melon_settings_screen(ctx: &ScreenContext) -> OptionsSubScreen<MelonOption> {
    OptionsSubScreen::new("melon.options.title", &SECTIONS, ctx)
}
