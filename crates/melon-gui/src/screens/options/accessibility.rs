//! Vanilla `AccessibilityOptionsScreen`, cut to the options Melon has. Most
//! of them live on another screen too (Chat, Music & Sounds, Video) and are
//! the same entries here; View Bobbing and the high contrast block outline
//! are only here, as in vanilla.

use crate::screen::{ConfigChange, ScreenAction, ScreenContext};
use crate::screens::options::chat::ChatOption;
use crate::screens::options::controls::controls_screen;
use crate::screens::options::sounds::SoundOption;
use crate::screens::options::video::VideoOption;
use crate::screens::options::{on_off_label, percent_label, value_label};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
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
}

/// Steps of the Darkness Pulsing slider.
const DARKNESS_STEPS: u32 = 100;
/// `notificationDisplayTime`'s `IntRange(5, 100)`, tenths: step 0 is 0.5x.
const NOTIFICATION_TENTHS: (u32, u32) = (5, 100);

use AccessibilityOption as A;
use melon_settings::options::Toggle;
use miraculix::cast::Cast;

// TODO(accessibility): vanilla's options Melon doesn't have yet, in its order:
// `highContrast` (the resource pack), `menuBackgroundBlurriness`,
// `glintSpeed`, `glintStrength`,
// `darkMojangStudiosBackground`,
// `panoramaSpeed`, `hideSplashTexts`, `narratorHotkey`,
// `rotateWithMinecart`; and the footer's "Accessibility Guide" link
// (`options.accessibility.link`) beside Done.
static SECTIONS: [Section<AccessibilityOption>; 1] = [Section {
    header: None,
    options: &[
        A::Chat(ChatOption::Narrator),
        A::Controls,
        A::Sound(SoundOption::Subtitles),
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
        A::HideSkyFlashes,
        A::HighContrastBlockOutline,
    ],
}];

impl OptionEntry for AccessibilityOption {
    fn slider(self, config: &Config) -> Option<(u32, u32)> {
        match self {
            A::Chat(o) => o.slider(config),
            A::Sound(o) => o.slider(config),
            A::Video(o) => o.slider(config),
            A::DarknessPulsing => Some((
                DARKNESS_STEPS,
                (config.darkness_effect_scale * f64::from(DARKNESS_STEPS))
                    .round()
                    .saturating_as::<u32>(),
            )),
            A::NotificationTime => {
                let (min, max) = NOTIFICATION_TENTHS;
                let tenths = (config.notification_display_time * 10.0)
                    .round()
                    .saturating_as::<u32>();
                Some((max - min, tenths.clamp(min, max) - min))
            }
            _ => None,
        }
    }

    fn set_step(self, step: u32) -> ConfigChange {
        match self {
            A::Chat(o) => o.set_step(step),
            A::Sound(o) => o.set_step(step),
            A::Video(o) => o.set_step(step),
            A::DarknessPulsing => Box::new(move |config| {
                config.darkness_effect_scale = f64::from(step) / f64::from(DARKNESS_STEPS);
            }),
            A::NotificationTime => Box::new(move |config| {
                let (min, max) = NOTIFICATION_TENTHS;
                config.notification_display_time = f64::from((step + min).min(max)) / 10.0;
            }),
            _ => Box::new(|_| {}),
        }
    }

    fn press(self, ctx: &ScreenContext) -> ConfigChange {
        match self {
            A::Chat(o) => o.press(ctx),
            A::Sound(o) => o.press(ctx),
            A::Video(o) => o.press(ctx),
            A::Controls | A::DarknessPulsing | A::NotificationTime => Box::new(|_| {}),
            A::HideSkyFlashes => Box::new(|config| {
                config.toggles.flip(Toggle::HideLightningFlash);
            }),
            A::BobView => Box::new(|config| config.toggles.flip(Toggle::BobView)),
            A::HighContrastBlockOutline => Box::new(|config| {
                config.toggles.flip(Toggle::HighContrastBlockOutline);
            }),
        }
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        match self {
            A::Chat(o) => o.label(config, lang),
            A::Sound(o) => o.label(config, lang),
            A::Video(o) => o.label(config, lang),
            A::Controls => lang.get("options.controls").to_owned(),
            A::BobView => on_off_label(
                lang,
                "options.viewBobbing",
                config.toggles.on(Toggle::BobView),
            ),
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
            A::HideSkyFlashes => on_off_label(
                lang,
                "options.hideLightningFlashes",
                config.toggles.on(Toggle::HideLightningFlash),
            ),
            A::HighContrastBlockOutline => on_off_label(
                lang,
                "options.accessibility.high_contrast_block_outline",
                config.toggles.on(Toggle::HighContrastBlockOutline),
            ),
        }
    }

    fn enabled(self) -> bool {
        match self {
            A::Chat(o) => o.enabled(),
            A::Sound(o) => o.enabled(),
            A::Video(o) => o.enabled(),
            _ => true,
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
            _ => None,
        }
    }
}

/// `AccessibilityOptionsScreen`.
pub(crate) fn accessibility_options_screen(
    ctx: &ScreenContext,
) -> OptionsSubScreen<AccessibilityOption> {
    OptionsSubScreen::new("options.accessibility.title", &SECTIONS, ctx)
}
