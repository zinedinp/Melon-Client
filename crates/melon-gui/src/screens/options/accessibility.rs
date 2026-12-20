//! Vanilla `AccessibilityOptionsScreen`. Many of its options live on another
//! screen too (Chat, Music & Sounds, Video) and are the same entries here.
//! What Melon has no use for yet is there but greyed out.

use crate::screen::{ConfigChange, ScreenAction, ScreenContext};
use crate::screens::options::chat::ChatOption;
use crate::screens::options::controls::controls_screen;
use crate::screens::options::sounds::SoundOption;
use crate::screens::options::video::VideoOption;
use crate::screens::options::{on_off_label, percent_label, percent_or_off_label, value_label};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use melon_assets::assets::packs::repository::{self, HIGH_CONTRAST_ID};
use melon_assets::i18n::Lang;
use melon_settings::options::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibilityOption {
    Chat(ChatOption),
    Sound(SoundOption),
    Video(VideoOption),
    /// The "Controls..." button beside the narrator.
    Controls,
    BobView,
    HighContrastBlockOutline,
    /// `darknessEffectScale`.
    DarknessPulsing,
    /// `hideLightningFlash`.
    HideSkyFlashes,
    /// `notificationDisplayTime`: how long toasts stay.
    NotificationTime,
    /// `highContrast`: the built-in resource pack.
    HighContrast,
    PanoramaSpeed,
    GlintSpeed,
    GlintStrength,
    HideSplashTexts,
    /// `darkMojangStudiosBackground` ("Monochrome Logo").
    MonochromeLogo,
    NarratorHotkey,
    RotateWithMinecart,
}

/// Steps of a `UnitDouble` slider.
const UNIT_STEPS: u32 = 100;
/// `CommonLinks.ACCESSIBILITY_HELP`.
const GUIDE_URL: &str = "https://aka.ms/MinecraftJavaAccessibility";
/// `notificationDisplayTime`'s `IntRange(5, 100)`, tenths: step 0 is 0.5x.
const NOTIFICATION_TENTHS: (u32, u32) = (5, 100);

use AccessibilityOption as A;
use melon_settings::options::Toggle;
use miraculix::cast::Cast;

static SECTIONS: [Section<AccessibilityOption>; 1] = [Section {
    header: None,
    options: &[
        A::Chat(ChatOption::Narrator),
        A::Controls,
        A::Sound(SoundOption::Subtitles),
        A::HighContrast,
        A::Video(VideoOption::MenuBlur),
        A::Chat(ChatOption::BackgroundOpacity),
        A::Chat(ChatOption::BackgroundWhere),
        A::Chat(ChatOption::Opacity),
        A::Chat(ChatOption::LineSpacing),
        A::Chat(ChatOption::Delay),
        A::NotificationTime,
        A::BobView,
        A::Video(VideoOption::DistortionEffects),
        A::Video(VideoOption::FovEffects),
        A::DarknessPulsing,
        A::Video(VideoOption::DamageTilt),
        A::GlintSpeed,
        A::GlintStrength,
        A::HideSkyFlashes,
        A::MonochromeLogo,
        A::PanoramaSpeed,
        A::HideSplashTexts,
        A::NarratorHotkey,
        A::RotateWithMinecart,
        A::HighContrastBlockOutline,
    ],
}];

impl AccessibilityOption {
    /// The unit value one of the screen's own sliders holds.
    const fn unit(self, config: &Config) -> Option<f64> {
        Some(match self {
            A::DarknessPulsing => config.darkness_effect_scale,
            A::PanoramaSpeed => config.panorama_speed,
            A::GlintSpeed => config.glint_speed,
            A::GlintStrength => config.glint_strength,
            _ => return None,
        })
    }

    const fn unit_mut(self, config: &mut Config) -> Option<&mut f64> {
        Some(match self {
            A::DarknessPulsing => &mut config.darkness_effect_scale,
            A::PanoramaSpeed => &mut config.panorama_speed,
            A::GlintSpeed => &mut config.glint_speed,
            A::GlintStrength => &mut config.glint_strength,
            _ => return None,
        })
    }

    /// One of the screen's own on/off options: its caption and toggle.
    const fn toggle(self) -> Option<(&'static str, Toggle)> {
        Some(match self {
            A::BobView => ("options.viewBobbing", Toggle::BobView),
            A::HideSkyFlashes => ("options.hideLightningFlashes", Toggle::HideLightningFlash),
            A::HideSplashTexts => ("options.hideSplashTexts", Toggle::HideSplashTexts),
            A::MonochromeLogo => (
                "options.darkMojangStudiosBackgroundColor",
                Toggle::DarkMojangStudiosBackground,
            ),
            A::NarratorHotkey => (
                "options.accessibility.narrator_hotkey",
                Toggle::NarratorHotkey,
            ),
            A::RotateWithMinecart => ("options.rotateWithMinecart", Toggle::RotateWithMinecart),
            A::HighContrastBlockOutline => (
                "options.accessibility.high_contrast_block_outline",
                Toggle::HighContrastBlockOutline,
            ),
            _ => return None,
        })
    }
}

/// Whether the High Contrast pack is selected.
fn high_contrast(config: &Config) -> bool {
    config
        .resource_packs
        .iter()
        .any(|id| id == HIGH_CONTRAST_ID)
}

/// `PackRepository.addPack` and `removePack` of the High Contrast pack.
fn flip_high_contrast(config: &mut Config) {
    if high_contrast(config) {
        config.resource_packs.retain(|id| id != HIGH_CONTRAST_ID);
    } else {
        config.resource_packs.push(HIGH_CONTRAST_ID.to_owned());
    }
}

impl OptionEntry for AccessibilityOption {
    fn slider(self, config: &Config) -> Option<(u32, u32)> {
        match self {
            A::Chat(o) => o.slider(config),
            A::Sound(o) => o.slider(config),
            A::Video(o) => o.slider(config),
            A::NotificationTime => {
                let (min, max) = NOTIFICATION_TENTHS;
                let tenths = (config.notification_display_time * 10.0)
                    .round()
                    .saturating_as::<u32>();
                Some((max - min, tenths.clamp(min, max) - min))
            }
            _ => {
                let value = self.unit(config)?;
                let step = (value * f64::from(UNIT_STEPS)).round();
                Some((UNIT_STEPS, step.saturating_as::<u32>()))
            }
        }
    }

    fn set_step(self, step: u32) -> ConfigChange {
        match self {
            A::Chat(o) => o.set_step(step),
            A::Sound(o) => o.set_step(step),
            A::Video(o) => o.set_step(step),
            A::NotificationTime => Box::new(move |config| {
                let (min, max) = NOTIFICATION_TENTHS;
                config.notification_display_time = f64::from((step + min).min(max)) / 10.0;
            }),
            _ => Box::new(move |config| {
                if let Some(value) = self.unit_mut(config) {
                    *value = f64::from(step) / f64::from(UNIT_STEPS);
                }
            }),
        }
    }

    fn press(self, ctx: &ScreenContext) -> ConfigChange {
        match self {
            A::Chat(o) => o.press(ctx),
            A::Sound(o) => o.press(ctx),
            A::Video(o) => o.press(ctx),
            A::HighContrast => Box::new(flip_high_contrast),
            _ => Box::new(move |config| {
                if let Some((_, toggle)) = self.toggle() {
                    config.toggles.flip(toggle);
                }
            }),
        }
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        match self {
            A::Chat(o) => o.label(config, lang),
            A::Sound(o) => o.label(config, lang),
            A::Video(o) => o.label(config, lang),
            A::Controls => lang.get("options.controls").to_owned(),
            A::DarknessPulsing => percent_label(
                lang,
                "options.darknessEffectScale",
                config.darkness_effect_scale,
            ),
            A::NotificationTime => value_label(
                lang,
                "options.notifications.display_time",
                &lang.format(
                    "options.multiplier",
                    &[&format!("{:.1}", config.notification_display_time)],
                ),
            ),
            A::HighContrast => on_off_label(
                lang,
                "options.accessibility.high_contrast",
                high_contrast(config),
            ),
            A::PanoramaSpeed => percent_label(
                lang,
                "options.accessibility.panorama_speed",
                config.panorama_speed,
            ),
            A::GlintSpeed => percent_or_off_label(lang, "options.glintSpeed", config.glint_speed),
            A::GlintStrength => {
                percent_or_off_label(lang, "options.glintStrength", config.glint_strength)
            }
            A::BobView
            | A::HideSkyFlashes
            | A::HideSplashTexts
            | A::MonochromeLogo
            | A::NarratorHotkey
            | A::RotateWithMinecart
            | A::HighContrastBlockOutline => {
                self.toggle().map_or_else(String::new, |(key, toggle)| {
                    on_off_label(lang, key, config.toggles.on(toggle))
                })
            }
        }
    }

    fn enabled(self) -> bool {
        match self {
            A::Chat(o) => o.enabled(),
            A::Sound(o) => o.enabled(),
            A::Video(o) => o.enabled(),
            // TODO(accessibility): a narrator, a Mojang screen, Minecart Improvements.
            A::MonochromeLogo | A::NarratorHotkey | A::RotateWithMinecart => false,
            _ => true,
        }
    }

    fn enabled_in(self, ctx: &ScreenContext) -> bool {
        match self {
            A::HighContrast => repository::has_builtin(ctx.assets_root, HIGH_CONTRAST_ID),
            _ => self.enabled(),
        }
    }

    fn open(self, ctx: &ScreenContext) -> Option<ScreenAction> {
        match self {
            A::Chat(o) => o.open(ctx),
            A::Sound(o) => o.open(ctx),
            A::Video(o) => o.open(ctx),
            A::Controls => Some(ScreenAction::open(controls_screen(ctx))),
            _ => None,
        }
    }

    fn tooltip(self, config: &Config) -> Option<&'static str> {
        match self {
            A::Chat(o) => o.tooltip(config),
            A::Sound(o) => o.tooltip(config),
            A::Video(o) => o.tooltip(config),
            A::HighContrastBlockOutline => {
                Some("options.accessibility.high_contrast_block_outline.tooltip")
            }
            A::DarknessPulsing => Some("options.darknessEffectScale.tooltip"),
            A::HideSkyFlashes => Some("options.hideLightningFlashes.tooltip"),
            A::NotificationTime => Some("options.notifications.display_time.tooltip"),
            A::HighContrast => Some("options.accessibility.high_contrast.tooltip"),
            A::GlintSpeed => Some("options.glintSpeed.tooltip"),
            A::GlintStrength => Some("options.glintStrength.tooltip"),
            A::HideSplashTexts => Some("options.hideSplashTexts.tooltip"),
            A::MonochromeLogo => Some("options.darkMojangStudiosBackgroundColor.tooltip"),
            A::NarratorHotkey if cfg!(target_os = "macos") => {
                Some("options.accessibility.narrator_hotkey.mac.tooltip")
            }
            A::NarratorHotkey => Some("options.accessibility.narrator_hotkey.tooltip"),
            A::RotateWithMinecart => Some("options.rotateWithMinecart.tooltip"),
            A::Controls | A::BobView | A::PanoramaSpeed => None,
        }
    }

    fn disabled_tooltip(self) -> Option<&'static str> {
        (self == A::HighContrast).then_some("options.accessibility.high_contrast.error.tooltip")
    }
}

/// `AccessibilityOptionsScreen`.
pub(crate) fn accessibility_options_screen(
    ctx: &ScreenContext,
) -> OptionsSubScreen<AccessibilityOption> {
    OptionsSubScreen::new("options.accessibility.title", &SECTIONS, ctx)
        .with_link("options.accessibility.link", GUIDE_URL)
}
