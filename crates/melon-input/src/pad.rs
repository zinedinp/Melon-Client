//! Gamepads: what each control does in the world and in inventories, and
//! how sticks, triggers, rumble and gyro feel. Melon's own; vanilla Java
//! has no controller support, so the defaults follow Bedrock's layout.
//!
//! Stored in `options.txt` as `melon.padKey_<action>:<bind>` and
//! `melon.pad<Option>:<value>`, beside vanilla's keys.

use std::borrow::Cow;
use std::fmt::Write as _;

use automatix::{Button, ButtonLayout, Deadzone, Side, StickCurve};
use melon_core::flags;
use melon_core::flags::Flags;

use crate::Action;

/// The name of no bind.
pub const PAD_UNKNOWN: &str = "pad.unknown";

/// Opens the pause menu and backs out of screens on every pad; not
/// rebindable, as on Bedrock.
pub const PAUSE: Button = Button::Start;

/// One pad control by its position, as automatix names it; with
/// [`PadSettings::button_layout`] by label, Nintendo's A is `South` too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadBind {
    Unbound,
    Button(Button),
    /// A button the pad's mapping leaves out, by its index.
    Extra(u8),
}

impl PadBind {
    /// `pad.south`, `pad.left_trigger`, `pad.extra.0`, `pad.unknown`.
    #[must_use]
    pub fn name(self) -> Cow<'static, str> {
        match self {
            Self::Unbound => Cow::Borrowed(PAD_UNKNOWN),
            Self::Button(button) => Cow::Owned(format!("pad.{}", button.name())),
            Self::Extra(index) => Cow::Owned(format!("pad.extra.{index}")),
        }
    }

    /// The bind `name` names; unknown names are unbound.
    #[must_use]
    pub fn parse(name: &str) -> Self {
        let Some(rest) = name.trim().strip_prefix("pad.") else {
            return Self::Unbound;
        };
        if let Some(index) = rest.strip_prefix("extra.") {
            return index.parse().map_or(Self::Unbound, Self::Extra);
        }
        Button::ALL
            .iter()
            .find(|b| b.name() == rest)
            .map_or(Self::Unbound, |&b| Self::Button(b))
    }

    #[must_use]
    pub const fn is_unbound(self) -> bool {
        matches!(self, Self::Unbound)
    }

    /// The translation key of its generic name (`melon.pad.button.south`),
    /// for when no glyph set names it.
    #[must_use]
    pub fn lang_key(self) -> Cow<'static, str> {
        match self {
            Self::Unbound => Cow::Borrowed("key.keyboard.unknown"),
            Self::Button(button) => Cow::Owned(format!("melon.pad.button.{}", button.name())),
            Self::Extra(_) => Cow::Borrowed("melon.pad.button.extra"),
        }
    }
}

/// Where a pad action works; binds collide only within one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadContext {
    /// Playing, no screen open.
    World,
    /// A container or the inventory, with the cursor on slots.
    Inventory,
}

macro_rules! pad_actions {
    ($($(#[$meta:meta])* $name:ident = $id:literal, $context:ident, $bind:expr;)*) => {
        /// What a pad control can do.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum PadAction {
            $($(#[$meta])* $name,)*
        }

        impl PadAction {
            pub const ALL: &'static [Self] = &[$(Self::$name),*];

            /// Its `options.txt` and translation id.
            #[must_use]
            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$name => $id,)*
                }
            }

            #[must_use]
            pub const fn context(self) -> PadContext {
                match self {
                    $(Self::$name => PadContext::$context,)*
                }
            }

            /// Bedrock's control for it, where Bedrock has one.
            #[must_use]
            pub const fn default_bind(self) -> PadBind {
                match self {
                    $(Self::$name => $bind,)*
                }
            }
        }
    };
}

const fn b(button: Button) -> PadBind {
    PadBind::Button(button)
}

pad_actions! {
    Jump = "jump", World, b(Button::South);
    Sneak = "sneak", World, b(Button::East);
    /// Bedrock's X: the inventory with the recipe book open, Java's
    /// crafting.
    Crafting = "crafting", World, b(Button::West);
    Inventory = "inventory", World, b(Button::North);
    HotbarPrev = "hotbarPrev", World, b(Button::LeftShoulder);
    HotbarNext = "hotbarNext", World, b(Button::RightShoulder);
    Use = "use", World, b(Button::LeftTrigger);
    Attack = "attack", World, b(Button::RightTrigger);
    Sprint = "sprint", World, b(Button::LeftStick);
    /// Bedrock has it on d-pad up; that is the radial menu here, so it
    /// moves to the right stick, as on the old console editions.
    TogglePerspective = "togglePerspective", World, b(Button::RightStick);
    /// Held: the whole stack.
    Drop = "drop", World, b(Button::DpadDown);
    Chat = "chat", World, b(Button::DpadRight);
    /// Bedrock's emote button; Java has no emotes.
    SwapOffhand = "swapOffhand", World, b(Button::DpadLeft);
    RadialMenu = "radialMenu", World, b(Button::DpadUp);
    PlayerList = "playerList", World, b(Button::Back);
    PickItem = "pickItem", World, PadBind::Unbound;
    Command = "command", World, PadBind::Unbound;
    Pickup = "inventory.pickup", Inventory, b(Button::South);
    /// Half a stack, or one item off the carried stack.
    PickupHalf = "inventory.pickupHalf", Inventory, b(Button::West);
    QuickMove = "inventory.quickMove", Inventory, b(Button::North);
    /// Puts a carried stack back first, closes when there is none.
    Close = "inventory.close", Inventory, b(Button::East);
    /// Held: the whole stack.
    DropItem = "inventory.drop", Inventory, b(Button::LeftTrigger);
    TabPrev = "inventory.tabPrev", Inventory, b(Button::LeftShoulder);
    TabNext = "inventory.tabNext", Inventory, b(Button::RightShoulder);
    SwapSlotOffhand = "inventory.swapOffhand", Inventory, b(Button::RightStick);
    ToggleRecipeBook = "inventory.recipeBook", Inventory, b(Button::LeftStick);
}

impl PadAction {
    /// The keyboard action it shares its effect with.
    #[must_use]
    pub const fn action(self) -> Option<Action> {
        Some(match self {
            Self::Jump => Action::Jump,
            Self::Sneak => Action::Sneak,
            Self::Sprint => Action::Sprint,
            Self::Use => Action::Use,
            Self::Attack => Action::Attack,
            Self::PickItem => Action::PickItem,
            Self::Drop => Action::Drop,
            Self::SwapOffhand => Action::SwapOffhand,
            Self::Inventory => Action::Inventory,
            Self::Chat => Action::Chat,
            Self::Command => Action::Command,
            Self::PlayerList => Action::PlayerList,
            Self::TogglePerspective => Action::TogglePerspective,
            _ => return None,
        })
    }

    /// `melon.pad.action.<id>`.
    #[must_use]
    pub fn lang_key(self) -> String {
        format!("melon.pad.action.{}", self.id())
    }

    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|a| a.id() == id)
    }
}

/// Every pad action's bind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadBinds {
    binds: Vec<PadBind>,
}

impl Default for PadBinds {
    fn default() -> Self {
        Self {
            binds: PadAction::ALL.iter().map(|a| a.default_bind()).collect(),
        }
    }
}

impl PadBinds {
    fn index(action: PadAction) -> usize {
        PadAction::ALL
            .iter()
            .position(|&a| a == action)
            .expect("PadAction::ALL lists every action")
    }

    #[must_use]
    pub fn get(&self, action: PadAction) -> PadBind {
        self.binds[Self::index(action)]
    }

    pub fn set(&mut self, action: PadAction, bind: PadBind) {
        self.binds[Self::index(action)] = bind;
    }

    pub fn reset(&mut self, action: PadAction) {
        self.set(action, action.default_bind());
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    #[must_use]
    pub fn is_default(&self, action: PadAction) -> bool {
        self.get(action) == action.default_bind()
    }

    #[must_use]
    pub fn any_changed(&self) -> bool {
        PadAction::ALL.iter().any(|&a| !self.is_default(a))
    }

    /// Whether another action of the same context has the same bind.
    #[must_use]
    pub fn has_collision(&self, action: PadAction) -> bool {
        let bind = self.get(action);
        !bind.is_unbound()
            && PadAction::ALL.iter().any(|&other| {
                other != action && other.context() == action.context() && self.get(other) == bind
            })
    }

    /// The actions `bind` does in `context`.
    pub fn actions_for(
        &self,
        bind: PadBind,
        context: PadContext,
    ) -> impl Iterator<Item = PadAction> + '_ {
        PadAction::ALL
            .iter()
            .copied()
            .filter(move |&a| a.context() == context && self.get(a) == bind)
    }
}

flags! {
    /// The pad's on/off options.
    pub enum PadToggle {
        /// Up on the right stick looks down.
        InvertY = "melon.padInvertY", off;
        /// As Bedrock: a pad cannot hold a stick and a face button at once
        /// comfortably.
        ToggleSneak = "melon.padToggleSneak", on;
        ToggleSprint = "melon.padToggleSprint", off;
        /// Sprint whenever the left stick is pushed all the way forward.
        AutoSprint = "melon.padAutoSprint", off;
        /// Nintendo's face buttons by position (B jumps) instead of by
        /// label (A jumps, as on Bedrock).
        NintendoByPosition = "melon.padNintendoByPosition", off;
        RumbleDamage = "melon.padRumbleDamage", on;
        RumbleBlockBreak = "melon.padRumbleBlockBreak", on;
        RumbleExplosion = "melon.padRumbleExplosion", on;
        /// What the buttons do, beside the HUD while playing.
        HudHints = "melon.padHudHints", on;
    }
}

macro_rules! choice {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $id:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            #[default]
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Its `options.txt` value and translation id.
            #[must_use]
            pub const fn id(self) -> &'static str {
                match self {
                    $(Self::$variant => $id),+
                }
            }

            #[must_use]
            pub fn from_id(id: &str) -> Self {
                Self::ALL.iter().copied().find(|v| v.id() == id).unwrap_or_default()
            }

            /// The choice after this one, around at the end.
            #[must_use]
            pub fn next(self) -> Self {
                let at = Self::ALL.iter().position(|&v| v == self);
                at.and_then(|at| Self::ALL.get(at + 1)).copied().unwrap_or_default()
            }
        }
    };
}

choice! {
    /// How the right stick's tilt turns into turning speed.
    LookCurve {
        /// Fine near the centre: aiming.
        Exponential = "exponential",
        Linear = "linear",
        /// Fine near the centre and the edge.
        Classic = "classic",
    }
}

choice! {
    /// How strongly the pad rumbles.
    RumbleLevel {
        Strong = "strong",
        Weak = "weak",
        Off = "off",
    }
}

choice! {
    /// When the gyro aims.
    GyroAim {
        Off = "off",
        /// While drawing a bow or crossbow, holding a trident or looking
        /// through a spyglass.
        Aiming = "aiming",
        Always = "always",
    }
}

choice! {
    /// The letters' arrangement on the keyboard a controller types by.
    KeyboardLayout {
        Qwerty = "qwerty",
        Qwertz = "qwertz",
        Azerty = "azerty",
    }
}

/// The pad options and binds.
#[derive(Clone, Debug, PartialEq)]
pub struct PadSettings {
    pub toggles: Flags<PadToggle>,
    /// Turning speed at full tilt, `0..=1` each way.
    pub look_x: f32,
    pub look_y: f32,
    pub look_curve: LookCurve,
    /// Each stick's dead zone, left then right.
    pub deadzones: [Deadzone; 2],
    /// How far a trigger is pulled to press, `0.05..=0.95`.
    pub trigger_threshold: f32,
    pub rumble: RumbleLevel,
    pub gyro: GyroAim,
    /// How fast the inventory cursor moves, `0..=1`.
    pub cursor_speed: f32,
    /// A glyph set to always show (`ps5`), or empty for the pad in hand.
    pub glyphs: String,
    /// The layout of the keyboard on screen.
    pub keyboard: KeyboardLayout,
    pub binds: PadBinds,
}

impl Default for PadSettings {
    fn default() -> Self {
        Self {
            toggles: Flags::default(),
            look_x: 0.5,
            look_y: 0.5,
            look_curve: LookCurve::default(),
            deadzones: [Deadzone::DEFAULT; 2],
            trigger_threshold: 0.5,
            rumble: RumbleLevel::default(),
            gyro: GyroAim::default(),
            cursor_speed: 0.5,
            glyphs: String::new(),
            keyboard: KeyboardLayout::default(),
            binds: PadBinds::default(),
        }
    }
}

/// Turning at full tilt, degrees a second, at look speed 0 and 1.
const TURN_SLOWEST: f32 = 60.0;
const TURN_FASTEST: f32 = 600.0;

impl PadSettings {
    #[must_use]
    pub fn button_layout(&self) -> ButtonLayout {
        if self.toggles.on(PadToggle::NintendoByPosition) {
            ButtonLayout::ByPosition
        } else {
            ButtonLayout::ByLabel
        }
    }

    #[must_use]
    pub fn stick_curve(&self) -> StickCurve {
        match self.look_curve {
            LookCurve::Exponential => StickCurve::Exponential(2.0),
            LookCurve::Linear => StickCurve::Linear,
            LookCurve::Classic => StickCurve::Classic,
        }
    }

    #[must_use]
    pub const fn deadzone(&self, side: Side) -> Deadzone {
        self.deadzones[side as usize]
    }

    #[must_use]
    pub const fn rumble_scale(&self) -> f32 {
        match self.rumble {
            RumbleLevel::Strong => 1.0,
            RumbleLevel::Weak => 0.4,
            RumbleLevel::Off => 0.0,
        }
    }

    /// Degrees a second at full tilt for a look speed of `0..=1`: 330 at
    /// the default 0.5.
    #[must_use]
    pub fn turn_speed(speed: f32) -> f32 {
        (TURN_FASTEST - TURN_SLOWEST).mul_add(speed.clamp(0.0, 1.0), TURN_SLOWEST)
    }

    /// Takes an `options.txt` line when it is one of the pad's.
    pub fn read(&mut self, name: &str, value: &str) -> bool {
        if self.toggles.read(name, value) {
            return true;
        }
        if let Some(action) = name
            .strip_prefix("melon.padKey_")
            .and_then(PadAction::from_id)
        {
            self.binds.set(action, PadBind::parse(value));
            return true;
        }
        let unit = |v: &str| {
            v.parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 1.0))
        };
        let value = value.trim_matches('"');
        match name {
            "melon.padLookX" => self.look_x = unit(value).unwrap_or(self.look_x),
            "melon.padLookY" => self.look_y = unit(value).unwrap_or(self.look_y),
            "melon.padLookCurve" => self.look_curve = LookCurve::from_id(value),
            "melon.padDeadzoneLeft" => {
                self.deadzones[0].inner = unit(value).unwrap_or(self.deadzones[0].inner);
            }
            "melon.padDeadzoneRight" => {
                self.deadzones[1].inner = unit(value).unwrap_or(self.deadzones[1].inner);
            }
            "melon.padOuterLeft" => {
                self.deadzones[0].outer = unit(value).unwrap_or(self.deadzones[0].outer);
            }
            "melon.padOuterRight" => {
                self.deadzones[1].outer = unit(value).unwrap_or(self.deadzones[1].outer);
            }
            "melon.padTriggerThreshold" => {
                self.trigger_threshold =
                    unit(value).map_or(self.trigger_threshold, |v| v.clamp(0.05, 0.95));
            }
            "melon.padRumble" => self.rumble = RumbleLevel::from_id(value),
            "melon.padGyro" => self.gyro = GyroAim::from_id(value),
            "melon.padCursorSpeed" => self.cursor_speed = unit(value).unwrap_or(self.cursor_speed),
            "melon.padGlyphs" => value.clone_into(&mut self.glyphs),
            "melon.padKeyboard" => self.keyboard = KeyboardLayout::from_id(value),
            _ => return false,
        }
        true
    }

    /// Appends the pad's `options.txt` lines.
    pub fn write(&self, out: &mut String) {
        self.toggles.write(out);
        let [left, right] = self.deadzones;
        let lines: [(&str, String); 13] = [
            ("melon.padLookX", self.look_x.to_string()),
            ("melon.padLookY", self.look_y.to_string()),
            ("melon.padLookCurve", self.look_curve.id().to_owned()),
            ("melon.padDeadzoneLeft", left.inner.to_string()),
            ("melon.padDeadzoneRight", right.inner.to_string()),
            ("melon.padOuterLeft", left.outer.to_string()),
            ("melon.padOuterRight", right.outer.to_string()),
            (
                "melon.padTriggerThreshold",
                self.trigger_threshold.to_string(),
            ),
            ("melon.padRumble", self.rumble.id().to_owned()),
            ("melon.padGyro", self.gyro.id().to_owned()),
            ("melon.padCursorSpeed", self.cursor_speed.to_string()),
            ("melon.padGlyphs", format!("\"{}\"", self.glyphs)),
            ("melon.padKeyboard", self.keyboard.id().to_owned()),
        ];
        for (name, value) in lines {
            let _ = writeln!(out, "{name}:{value}");
        }
        for &action in PadAction::ALL {
            let _ = writeln!(
                out,
                "melon.padKey_{}:{}",
                action.id(),
                self.binds.get(action).name()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_bedrock_and_never_collide() {
        let binds = PadBinds::default();
        assert_eq!(binds.get(PadAction::Jump), PadBind::Button(Button::South));
        assert_eq!(
            binds.get(PadAction::Attack),
            PadBind::Button(Button::RightTrigger)
        );
        assert_eq!(
            binds.get(PadAction::SwapOffhand),
            PadBind::Button(Button::DpadLeft)
        );
        assert_eq!(
            binds.get(PadAction::RadialMenu),
            PadBind::Button(Button::DpadUp)
        );
        for &action in PadAction::ALL {
            assert!(!binds.has_collision(action), "{action:?}");
            assert_ne!(action.default_bind(), PadBind::Button(PAUSE), "{action:?}");
        }
    }

    #[test]
    fn collisions_stay_within_a_context() {
        let mut binds = PadBinds::default();
        // South jumps in the world and picks up in inventories: no clash.
        assert!(!binds.has_collision(PadAction::Pickup));
        binds.set(PadAction::Chat, PadBind::Button(Button::South));
        assert!(binds.has_collision(PadAction::Chat) && binds.has_collision(PadAction::Jump));
        assert!(!binds.has_collision(PadAction::Pickup));
        let world: Vec<_> = binds
            .actions_for(PadBind::Button(Button::South), PadContext::World)
            .collect();
        assert_eq!(world, [PadAction::Jump, PadAction::Chat]);
    }

    #[test]
    fn binds_round_trip_by_name() {
        for bind in [
            PadBind::Unbound,
            PadBind::Button(Button::LeftTrigger),
            PadBind::Button(Button::RightPaddle2),
            PadBind::Extra(3),
        ] {
            assert_eq!(PadBind::parse(&bind.name()), bind);
        }
        assert_eq!(PadBind::parse("key.keyboard.a"), PadBind::Unbound);
        assert_eq!(PadBind::parse("pad.nonsense"), PadBind::Unbound);
    }

    #[test]
    fn options_round_trip() {
        let mut settings = PadSettings {
            look_x: 0.25,
            look_curve: LookCurve::Classic,
            rumble: RumbleLevel::Weak,
            gyro: GyroAim::Aiming,
            glyphs: "ps5".to_owned(),
            keyboard: KeyboardLayout::Azerty,
            ..PadSettings::default()
        };
        settings.deadzones[1].inner = 0.2;
        settings.toggles.set(PadToggle::NintendoByPosition, true);
        settings
            .binds
            .set(PadAction::PickItem, PadBind::Button(Button::LeftPaddle1));
        let mut text = String::new();
        settings.write(&mut text);
        let mut back = PadSettings::default();
        for (name, value) in text.lines().filter_map(|l| l.split_once(':')) {
            assert!(back.read(name, value), "{name}");
        }
        assert_eq!(back, settings);
        assert_eq!(back.button_layout(), ButtonLayout::ByPosition);
        assert!(!back.read("fov", "70"));
    }

    #[test]
    fn turning_speed_spans_its_range() {
        assert!((PadSettings::turn_speed(0.0) - TURN_SLOWEST).abs() < f32::EPSILON);
        assert!((PadSettings::turn_speed(0.5) - 330.0).abs() < 1e-3);
        assert!((PadSettings::turn_speed(2.0) - TURN_FASTEST).abs() < f32::EPSILON);
    }
}
