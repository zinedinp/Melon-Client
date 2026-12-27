//! Which controller button does what: a button per action, pressed to wait for the
//! controller button to give it ([`crate::input_state::pad_capture`]; the game
//! hands the next one pressed over, the pause button for none).

use crate::input_state::{pad_capture, set_pad_capture};
use crate::screen::{ConfigChange, ScreenContext};
use crate::widgets::options_list::{OptionEntry, OptionsSubScreen, Section};
use melon_assets::i18n::Lang;
use melon_settings::input::pad::PadAction;
use melon_settings::options::Config;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindOption {
    Action(PadAction),
    /// Every action back to its default.
    Reset,
}

const fn of(action: PadAction) -> BindOption {
    BindOption::Action(action)
}

static SECTIONS: [Section<BindOption>; 3] = [
    Section {
        header: Some("melon.options.controller.binds.world"),
        options: &[
            of(PadAction::Jump),
            of(PadAction::Sneak),
            of(PadAction::Sprint),
            of(PadAction::Attack),
            of(PadAction::Use),
            of(PadAction::PickItem),
            of(PadAction::Inventory),
            of(PadAction::Crafting),
            of(PadAction::HotbarPrev),
            of(PadAction::HotbarNext),
            of(PadAction::Drop),
            of(PadAction::SwapOffhand),
            of(PadAction::Chat),
            of(PadAction::Command),
            of(PadAction::PlayerList),
            of(PadAction::TogglePerspective),
            of(PadAction::RadialMenu),
        ],
    },
    Section {
        header: Some("melon.options.controller.binds.inventory"),
        options: &[
            of(PadAction::Pickup),
            of(PadAction::PickupHalf),
            of(PadAction::QuickMove),
            of(PadAction::DropItem),
            of(PadAction::Close),
            of(PadAction::TabPrev),
            of(PadAction::TabNext),
            of(PadAction::SwapSlotOffhand),
            of(PadAction::ToggleRecipeBook),
        ],
    },
    Section {
        header: None,
        options: &[BindOption::Reset],
    },
];

impl OptionEntry for BindOption {
    fn press(self, _ctx: &ScreenContext) -> ConfigChange {
        match self {
            Self::Action(action) => {
                // Pressed again, it stops waiting.
                let waiting = pad_capture() == Some(action);
                set_pad_capture((!waiting).then_some(action));
                Box::new(|_| {})
            }
            Self::Reset => {
                set_pad_capture(None);
                Box::new(|config| config.input.pad.binds.reset_all())
            }
        }
    }

    fn label(self, config: &Config, lang: &Lang) -> String {
        let Self::Action(action) = self else {
            return lang.get("controls.resetAll").to_owned();
        };
        let binds = &config.input.pad.binds;
        let (bind, name) = (binds.get(action).lang_key(), action.lang_key());
        let (bind, name) = (lang.get_dynamic(&bind), lang.get_dynamic(&name));
        if pad_capture() == Some(action) {
            format!("{name}: > {bind} <")
        } else if binds.has_collision(action) {
            format!("{name}: [ {bind} ]")
        } else {
            format!("{name}: {bind}")
        }
    }

    fn wide(self) -> bool {
        self == Self::Reset
    }
}

/// The controller's button assignments.
pub(crate) fn controller_binds_screen(ctx: &ScreenContext) -> OptionsSubScreen<BindOption> {
    set_pad_capture(None);
    OptionsSubScreen::new("melon.options.controller.binds.title", &SECTIONS, ctx)
}
