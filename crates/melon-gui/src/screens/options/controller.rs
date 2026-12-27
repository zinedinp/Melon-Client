//! Melon's controller options, under Controls: how looking, the sticks, rumble and
//! the hints feel, and the way to the buttons' assignments.

use crate::screen::{ConfigChange, ScreenAction, ScreenContext};
use crate::screens::options::controller_binds::controller_binds_screen;
use crate::screens::options::{on_off_label, value_label};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use crate::widgets::pad_keyboard::layout_name;
use melon_assets::i18n::Lang;
use melon_settings::input::pad::{PadSettings, PadToggle};
use melon_settings::options::Config;
use miraculix::cast::Cast;

/// The glyph sets to choose from; the first, empty, follows the controller in hand.
const GLYPH_SETS: [&str; 9] = [
    "",
    "xbox_one",
    "xbox360",
    "ps5",
    "ps4",
    "ps3",
    "switch_pro",
    "steam_deck",
    "generic",
];

/// The options that are sliders, in the order [`ControllerOption::hundredths`]
/// reads them.
const SLIDERS: [ControllerOption; 8] = [
    ControllerOption::LookX,
    ControllerOption::LookY,
    ControllerOption::DeadzoneLeft,
    ControllerOption::DeadzoneRight,
    ControllerOption::OuterLeft,
    ControllerOption::OuterRight,
    ControllerOption::TriggerThreshold,
    ControllerOption::CursorSpeed,
];

/// A slider's steps: a hundredth each.
const STEPS: u32 = 100;
/// The trigger's threshold goes from 5 to 95 hundredths.
const TRIGGER_MIN: u32 = 5;
const TRIGGER_STEPS: u32 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ControllerOption {
    Binds,
    LookX,
    LookY,
    LookCurve,
    InvertY,
    DeadzoneLeft,
    DeadzoneRight,
    OuterLeft,
    OuterRight,
    TriggerThreshold,
    CursorSpeed,
    ToggleSneak,
    ToggleSprint,
    AutoSprint,
    NintendoByPosition,
    Rumble,
    RumbleDamage,
    RumbleBlockBreak,
    RumbleExplosion,
    Gyro,
    Glyphs,
    HudHints,
    KeyboardLayout,
}

static SECTIONS: [Section<ControllerOption>; 5] = [
    Section {
        header: None,
        options: &[
            ControllerOption::Binds,
            ControllerOption::NintendoByPosition,
            ControllerOption::ToggleSneak,
            ControllerOption::ToggleSprint,
            ControllerOption::AutoSprint,
        ],
    },
    Section {
        header: Some("melon.options.controller.section.look"),
        options: &[
            ControllerOption::LookX,
            ControllerOption::LookY,
            ControllerOption::LookCurve,
            ControllerOption::InvertY,
            ControllerOption::Gyro,
            ControllerOption::CursorSpeed,
        ],
    },
    Section {
        header: Some("melon.options.controller.section.sticks"),
        options: &[
            ControllerOption::DeadzoneLeft,
            ControllerOption::DeadzoneRight,
            ControllerOption::OuterLeft,
            ControllerOption::OuterRight,
            ControllerOption::TriggerThreshold,
        ],
    },
    Section {
        header: Some("melon.options.controller.section.rumble"),
        options: &[
            ControllerOption::Rumble,
            ControllerOption::RumbleDamage,
            ControllerOption::RumbleBlockBreak,
            ControllerOption::RumbleExplosion,
        ],
    },
    Section {
        header: Some("melon.options.controller.section.display"),
        options: &[
            ControllerOption::Glyphs,
            ControllerOption::HudHints,
            ControllerOption::KeyboardLayout,
        ],
    },
];

impl ControllerOption {
    /// Its caption's translation key.
    const fn key(self) -> &'static str {
        match self {
            Self::Binds => "melon.options.controller.binds",
            Self::LookX => "melon.options.controller.lookX",
            Self::LookY => "melon.options.controller.lookY",
            Self::LookCurve => "melon.options.controller.lookCurve",
            Self::InvertY => "melon.options.controller.invertY",
            Self::DeadzoneLeft => "melon.options.controller.deadzoneLeft",
            Self::DeadzoneRight => "melon.options.controller.deadzoneRight",
            Self::OuterLeft => "melon.options.controller.outerLeft",
            Self::OuterRight => "melon.options.controller.outerRight",
            Self::TriggerThreshold => "melon.options.controller.triggerThreshold",
            Self::CursorSpeed => "melon.options.controller.cursorSpeed",
            Self::ToggleSneak => "melon.options.controller.toggleSneak",
            Self::ToggleSprint => "melon.options.controller.toggleSprint",
            Self::AutoSprint => "melon.options.controller.autoSprint",
            Self::NintendoByPosition => "melon.options.controller.nintendoByPosition",
            Self::Rumble => "melon.options.controller.rumble",
            Self::RumbleDamage => "melon.options.controller.rumbleDamage",
            Self::RumbleBlockBreak => "melon.options.controller.rumbleBlockBreak",
            Self::RumbleExplosion => "melon.options.controller.rumbleExplosion",
            Self::Gyro => "melon.options.controller.gyro",
            Self::Glyphs => "melon.options.controller.glyphs",
            Self::HudHints => "melon.options.controller.hudHints",
            Self::KeyboardLayout => "melon.options.controller.keyboard",
        }
    }

    /// The on/off option it flips, if it is one.
    const fn toggle(self) -> Option<PadToggle> {
        Some(match self {
            Self::InvertY => PadToggle::InvertY,
            Self::ToggleSneak => PadToggle::ToggleSneak,
            Self::ToggleSprint => PadToggle::ToggleSprint,
            Self::AutoSprint => PadToggle::AutoSprint,
            Self::NintendoByPosition => PadToggle::NintendoByPosition,
            Self::RumbleDamage => PadToggle::RumbleDamage,
            Self::RumbleBlockBreak => PadToggle::RumbleBlockBreak,
            Self::RumbleExplosion => PadToggle::RumbleExplosion,
            Self::HudHints => PadToggle::HudHints,
            Self::Binds
            | Self::LookX
            | Self::LookY
            | Self::LookCurve
            | Self::DeadzoneLeft
            | Self::DeadzoneRight
            | Self::OuterLeft
            | Self::OuterRight
            | Self::TriggerThreshold
            | Self::CursorSpeed
            | Self::Rumble
            | Self::Gyro
            | Self::Glyphs
            | Self::KeyboardLayout => return None,
        })
    }

    /// The value a slider shows, `0..=1`, if it is one.
    fn value(self, pad: &mut PadSettings) -> Option<&mut f32> {
        Some(match self {
            Self::LookX => &mut pad.look_x,
            Self::LookY => &mut pad.look_y,
            Self::DeadzoneLeft => &mut pad.deadzones[0].inner,
            Self::DeadzoneRight => &mut pad.deadzones[1].inner,
            Self::OuterLeft => &mut pad.deadzones[0].outer,
            Self::OuterRight => &mut pad.deadzones[1].outer,
            Self::TriggerThreshold => &mut pad.trigger_threshold,
            Self::CursorSpeed => &mut pad.cursor_speed,
            Self::Binds
            | Self::LookCurve
            | Self::InvertY
            | Self::ToggleSneak
            | Self::ToggleSprint
            | Self::AutoSprint
            | Self::NintendoByPosition
            | Self::Rumble
            | Self::RumbleDamage
            | Self::RumbleBlockBreak
            | Self::RumbleExplosion
            | Self::Gyro
            | Self::Glyphs
            | Self::HudHints
            | Self::KeyboardLayout => return None,
        })
    }

    /// A slider's first step in hundredths, and how many steps it has.
    const fn range(self) -> (u32, u32) {
        if matches!(self, Self::TriggerThreshold) {
            (TRIGGER_MIN, TRIGGER_STEPS)
        } else {
            (0, STEPS)
        }
    }

    /// A slider's value in hundredths.
    fn hundredths(self, config: &Config) -> Option<u32> {
        let pad = &config.input.pad;
        let [left, right] = pad.deadzones;
        // The sliders' values, without borrowing the options to change them.
        let values = [
            pad.look_x,
            pad.look_y,
            left.inner,
            right.inner,
            left.outer,
            right.outer,
            pad.trigger_threshold,
            pad.cursor_speed,
        ];
        let at = SLIDERS.iter().position(|&slider| slider == self)?;
        let value = *values.get(at)?;
        Some((value * 100.0).round().saturating_as::<u32>())
    }

    fn apply_press(self, config: &mut Config) {
        let pad = &mut config.input.pad;
        if let Some(toggle) = self.toggle() {
            pad.toggles.flip(toggle);
            return;
        }
        match self {
            Self::LookCurve => pad.look_curve = pad.look_curve.next(),
            Self::Rumble => pad.rumble = pad.rumble.next(),
            Self::Gyro => pad.gyro = pad.gyro.next(),
            Self::KeyboardLayout => pad.keyboard = pad.keyboard.next(),
            Self::Glyphs => {
                let at = GLYPH_SETS.iter().position(|&set| set == pad.glyphs);
                let next = at.map_or(0, |at| (at + 1) % GLYPH_SETS.len());
                GLYPH_SETS[next].clone_into(&mut pad.glyphs);
            }
            // Sliders, the toggles above and the binds' screen.
            Self::Binds
            | Self::LookX
            | Self::LookY
            | Self::InvertY
            | Self::DeadzoneLeft
            | Self::DeadzoneRight
            | Self::OuterLeft
            | Self::OuterRight
            | Self::TriggerThreshold
            | Self::CursorSpeed
            | Self::ToggleSneak
            | Self::ToggleSprint
            | Self::AutoSprint
            | Self::NintendoByPosition
            | Self::RumbleDamage
            | Self::RumbleBlockBreak
            | Self::RumbleExplosion
            | Self::HudHints => {}
        }
    }
}

/// A choice's value under `caption`: `<caption>.<id>` names it.
fn choice_label(lang: &Lang, caption: &'static str, id: &str) -> String {
    let key = format!("{caption}.{id}");
    value_label(lang, caption, lang.get_dynamic(&key))
}

impl OptionEntry for ControllerOption {
    fn slider(self, config: &Config) -> Option<(u32, u32)> {
        let (first, steps) = self.range();
        let step = self.hundredths(config)?.saturating_sub(first).min(steps);
        Some((steps, step))
    }

    fn set_step(self, step: u32) -> ConfigChange {
        Box::new(move |config| {
            let (first, _) = self.range();
            if let Some(value) = self.value(&mut config.input.pad) {
                *value = (first + step).nearest_as::<f32>() / 100.0;
            }
        })
    }

    fn press(self, _ctx: &ScreenContext) -> ConfigChange {
        Box::new(move |config| self.apply_press(config))
    }

    fn open(self, ctx: &ScreenContext) -> Option<ScreenAction> {
        (self == Self::Binds).then(|| ScreenAction::open(controller_binds_screen(ctx)))
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        let pad = &config.input.pad;
        let key = self.key();
        if let Some(toggle) = self.toggle() {
            return on_off_label(lang, key, pad.toggles.on(toggle));
        }
        if let Some(percent) = self.hundredths(config) {
            return lang.format(
                "options.percent_value",
                &[lang.get(key), &percent.to_string()],
            );
        }
        match self {
            Self::LookCurve => choice_label(lang, key, pad.look_curve.id()),
            Self::Rumble => choice_label(lang, key, pad.rumble.id()),
            Self::Gyro => choice_label(lang, key, pad.gyro.id()),
            Self::KeyboardLayout => value_label(lang, key, layout_name(pad.keyboard)),
            Self::Glyphs if pad.glyphs.is_empty() => choice_label(lang, key, "auto"),
            Self::Glyphs => value_label(lang, key, &pad.glyphs),
            // The binds' screen; sliders and toggles are named above.
            Self::Binds
            | Self::LookX
            | Self::LookY
            | Self::InvertY
            | Self::DeadzoneLeft
            | Self::DeadzoneRight
            | Self::OuterLeft
            | Self::OuterRight
            | Self::TriggerThreshold
            | Self::CursorSpeed
            | Self::ToggleSneak
            | Self::ToggleSprint
            | Self::AutoSprint
            | Self::NintendoByPosition
            | Self::RumbleDamage
            | Self::RumbleBlockBreak
            | Self::RumbleExplosion
            | Self::HudHints => lang.get(key).to_owned(),
        }
    }

    fn tooltip(self, _config: &Config) -> Option<&'static str> {
        match self {
            Self::KeyboardLayout => Some("melon.options.controller.keyboard.tooltip"),
            Self::NintendoByPosition => Some("melon.options.controller.nintendoByPosition.tooltip"),
            Self::AutoSprint => Some("melon.options.controller.autoSprint.tooltip"),
            Self::OuterLeft | Self::OuterRight => Some("melon.options.controller.outer.tooltip"),
            Self::DeadzoneLeft | Self::DeadzoneRight => {
                Some("melon.options.controller.deadzone.tooltip")
            }
            Self::Glyphs => Some("melon.options.controller.glyphs.tooltip"),
            Self::HudHints => Some("melon.options.controller.hudHints.tooltip"),
            Self::Binds
            | Self::LookX
            | Self::LookY
            | Self::LookCurve
            | Self::InvertY
            | Self::TriggerThreshold
            | Self::CursorSpeed
            | Self::ToggleSneak
            | Self::ToggleSprint
            | Self::Rumble
            | Self::RumbleDamage
            | Self::RumbleBlockBreak
            | Self::RumbleExplosion
            | Self::Gyro => None,
        }
    }
}

/// The controller options.
pub(crate) fn controller_settings_screen(
    ctx: &ScreenContext,
) -> OptionsSubScreen<ControllerOption> {
    OptionsSubScreen::new("melon.options.controller.title", &SECTIONS, ctx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_shows_what_it_sets() {
        let mut config = Config::default();
        for option in SLIDERS {
            let (steps, _) = option.slider(&config).expect("a slider");
            option.set_step(steps / 4)(&mut config);
            assert_eq!(
                option.slider(&config),
                Some((steps, steps / 4)),
                "{option:?}"
            );
            assert!(option.value(&mut config.input.pad).is_some());
        }
        assert!((config.input.pad.trigger_threshold - 0.27).abs() < 1e-6);
        assert_eq!(ControllerOption::Rumble.slider(&config), None);
    }

    #[test]
    fn pressing_goes_through_the_choices_and_flips_the_toggles() {
        let mut config = Config::default();
        let hints = config.input.pad.toggles.on(PadToggle::HudHints);
        ControllerOption::HudHints.apply_press(&mut config);
        assert_ne!(config.input.pad.toggles.on(PadToggle::HudHints), hints);
        for _ in 0..GLYPH_SETS.len() {
            ControllerOption::Glyphs.apply_press(&mut config);
        }
        assert!(config.input.pad.glyphs.is_empty(), "around to automatic");
        "my_set".clone_into(&mut config.input.pad.glyphs);
        ControllerOption::Glyphs.apply_press(&mut config);
        assert!(
            config.input.pad.glyphs.is_empty(),
            "an unknown set starts over"
        );
    }
}
