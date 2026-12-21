//! The keys that steer the player, with vanilla's default bindings.

use melon_net::play::game::{InputKey, PlayerInput};
use melon_settings::input::InputToggle;
use melon_settings::input::{Action, InputBind, InputSettings};
use melon_world::player::MoveInput;

melon_core::bits! {
    /// [`Keys`]'s on/off fields.
    pub enum KeyFlag {
        Forward,
        Back,
        Left,
        Right,
        Jump,
        Sprint,
        Sneak,
        /// `keySaveHotbarActivator` (C) and `keyLoadHotbarActivator` (X).
        SaveHotbar,
        LoadHotbar,
        /// `keyPlayerList` (Tab): the player list shows while it is held.
        PlayerList,
        /// F3 held (`keyDebugModifier`), and whether it was used for a combination.
        F3Held,
        F3Used,
        Attack,
        UseItem,
        PickItem,
        /// The look panel's details key.
        LookDetails,
        /// `keySpectatorOutlines` held.
        SpectatorOutlines,
    }
}

/// WASD, Space, Left Shift (`keyShift`, sneak) and Left Control (`keySprint`).
#[derive(Default)]
pub struct Keys {
    /// The [`KeyFlag`]s that are on.
    pub flags: melon_core::bits::Bits<KeyFlag>,
    /// The mouse in GUI pixels, and which buttons are down (left, right, middle).
    pub mouse: (f32, f32),
    pub buttons: [bool; 3],
    /// `KeyMapping.clickCount` waiting for `consumeClick`.
    pub attack_clicks: u32,
    pub use_clicks: u32,
    pub pick_clicks: u32,
    /// The pads' left stick: strafe (right positive) and forward, `-1..=1`.
    pub pad_move: [f32; 2],
    /// When a pad's drop went down, while it is held.
    pub pad_drop: Option<std::time::Instant>,
    /// The sprint is a pad's, and ends when its stick lets go.
    pub pad_sprint: bool,
    /// Shift and Control for a click of the keys' navigation (a controller's quick
    /// move), over the ones held.
    pub nav_modifiers: Option<(bool, bool)>,
}

impl Keys {
    /// `KeyboardInput.tick`: the held keys as this tick's movement input;
    /// on an axis no key holds, the pads' stick, as far as it is pushed.
    #[must_use]
    pub fn movement(&self) -> MoveInput {
        let or_pad = |keys: f32, pad: f32| if keys == 0.0 { pad } else { keys };
        let [strafe, forward] = self.pad_move;
        let back_key = self.flags.on(KeyFlag::Back);
        let pad_forward = !(self.flags.on(KeyFlag::Forward) || back_key);
        MoveInput {
            forward: or_pad(
                impulse(
                    self.flags.on(KeyFlag::Forward),
                    self.flags.on(KeyFlag::Back),
                ),
                forward,
            ),
            backward: back_key || (pad_forward && forward < 0.0),
            strafe: or_pad(
                impulse(self.flags.on(KeyFlag::Right), self.flags.on(KeyFlag::Left)),
                strafe,
            ),
            jump: self.flags.on(KeyFlag::Jump),
            sprint: self.flags.on(KeyFlag::Sprint),
            sneak: self.flags.on(KeyFlag::Sneak),
        }
    }

    /// `KeyboardInput.tick`'s `keyPresses`: each movement key as held, both
    /// of a pair when both are; on an axis no key holds, the pads' stick.
    #[must_use]
    pub fn presses(&self) -> PlayerInput {
        let input = self.movement();
        let key = |flag: KeyFlag, from_pad: bool| self.flags.on(flag) || from_pad;
        let (forward, back) = (
            self.flags.on(KeyFlag::Forward),
            self.flags.on(KeyFlag::Back),
        );
        let (left, right) = (self.flags.on(KeyFlag::Left), self.flags.on(KeyFlag::Right));
        let pad_forward = !(forward || back);
        let pad_strafe = !(left || right);
        PlayerInput::default()
            .with(
                InputKey::Forward,
                key(KeyFlag::Forward, pad_forward && input.forward > 0.0),
            )
            .with(InputKey::Backward, input.backward)
            .with(
                InputKey::Left,
                key(KeyFlag::Left, pad_strafe && input.strafe < 0.0),
            )
            .with(
                InputKey::Right,
                key(KeyFlag::Right, pad_strafe && input.strafe > 0.0),
            )
            .with(InputKey::Jump, input.jump)
            .with(InputKey::Sneak, input.sneak)
            .with(InputKey::Sprint, input.sprint)
    }

    /// `KeyMapping.set` / `click` for every action mapped to `bind`.
    pub fn apply_bind(&mut self, bind: &InputBind, pressed: bool, input: &InputSettings) {
        for action in input.binds.actions_for(bind) {
            self.set_action(action, pressed, input);
        }
    }

    fn set_action(&mut self, action: Action, pressed: bool, input: &InputSettings) {
        let toggle = action.is_toggle()
            && match action {
                Action::Sneak => input.toggles.on(InputToggle::ToggleCrouch),
                Action::Sprint => input.toggles.on(InputToggle::ToggleSprint),
                _ => false,
            };
        if toggle {
            if pressed {
                match action {
                    Action::Sneak => self.flags.flip(KeyFlag::Sneak),
                    Action::Sprint => self.flags.flip(KeyFlag::Sprint),
                    _ => {}
                }
            }
            return;
        }
        self.hold(action, pressed);
    }

    /// An action held or let go as it is, with no toggling: `KeyMapping.set`.
    pub fn hold(&mut self, action: Action, pressed: bool) {
        let flag = match action {
            Action::Forward => KeyFlag::Forward,
            Action::Back => KeyFlag::Back,
            Action::Left => KeyFlag::Left,
            Action::Right => KeyFlag::Right,
            Action::Jump => KeyFlag::Jump,
            Action::Sprint => KeyFlag::Sprint,
            Action::Sneak => KeyFlag::Sneak,
            Action::SaveHotbar => KeyFlag::SaveHotbar,
            Action::LoadHotbar => KeyFlag::LoadHotbar,
            Action::PlayerList => KeyFlag::PlayerList,
            Action::Attack => KeyFlag::Attack,
            Action::Use => KeyFlag::UseItem,
            Action::PickItem => KeyFlag::PickItem,
            Action::LookDetails => KeyFlag::LookDetails,
            Action::SpectatorOutlines => KeyFlag::SpectatorOutlines,
            _ => return,
        };
        self.flags.set(flag, pressed);
        if pressed {
            match action {
                Action::Attack => self.attack_clicks += 1,
                Action::Use => self.use_clicks += 1,
                Action::PickItem => self.pick_clicks += 1,
                _ => {}
            }
        }
    }

    /// `KeyMapping.consumeClick`.
    pub fn consume_attack(&mut self) -> bool {
        consume(&mut self.attack_clicks)
    }

    pub fn consume_use(&mut self) -> bool {
        consume(&mut self.use_clicks)
    }

    /// An attack click waits, without taking it.
    #[must_use]
    pub fn attack_clicked(&self) -> bool {
        self.attack_clicks > 0
    }

    #[must_use]
    pub fn use_clicked(&self) -> bool {
        self.use_clicks > 0
    }

    pub fn consume_pick(&mut self) -> bool {
        consume(&mut self.pick_clicks)
    }

    /// `MouseHandler.releaseMouse` while a screen opens.
    pub fn clear_clicks(&mut self) {
        self.attack_clicks = 0;
        self.use_clicks = 0;
        self.pick_clicks = 0;
        self.flags.set(KeyFlag::Attack, false);
        self.flags.set(KeyFlag::UseItem, false);
        self.flags.set(KeyFlag::PickItem, false);
        self.flags.set(KeyFlag::PlayerList, false);
        self.flags.set(KeyFlag::LookDetails, false);
        self.flags.set(KeyFlag::SpectatorOutlines, false);
    }
}

fn consume(clicks: &mut u32) -> bool {
    if *clicks == 0 {
        return false;
    }
    *clicks -= 1;
    true
}

/// `KeyboardInput.calculateImpulse`: `+1`, `-1`, or `0` for both or neither.
fn impulse(positive: bool, negative: bool) -> f32 {
    f32::from(i8::from(positive) - i8::from(negative))
}

/// `ServerboundPlayerInputPacket`'s flags for a movement input.
#[must_use]
pub fn player_input(input: MoveInput) -> PlayerInput {
    PlayerInput::default()
        .with(InputKey::Forward, input.forward > 0.0)
        .with(InputKey::Backward, input.forward < 0.0)
        .with(InputKey::Left, input.strafe < 0.0)
        .with(InputKey::Right, input.strafe > 0.0)
        .with(InputKey::Jump, input.jump)
        .with(InputKey::Sneak, input.sneak)
        .with(InputKey::Sprint, input.sprint)
}

pub use melon_gui::overlay::container_input::hotbar_key;

#[cfg(test)]
mod tests {
    use super::*;
    use melon_settings::input::InputBind;

    #[test]
    fn the_stick_moves_where_no_key_does() {
        let mut keys = Keys {
            pad_move: [0.5, -0.25],
            ..Keys::default()
        };
        let input = keys.movement();
        assert!((input.strafe - 0.5).abs() < f32::EPSILON);
        assert!((input.forward + 0.25).abs() < f32::EPSILON);
        keys.flags.set(KeyFlag::Forward, true);
        assert!(
            (keys.movement().forward - 1.0).abs() < f32::EPSILON,
            "keys win"
        );
        assert!((keys.movement().strafe - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn forward_and_back_together_are_both_pressed_and_cancel_as_movement() {
        let mut keys = Keys::default();
        keys.flags.set(KeyFlag::Forward, true);
        keys.flags.set(KeyFlag::Back, true);
        let presses = keys.presses();
        assert!(presses.on(InputKey::Forward) && presses.on(InputKey::Backward));
        assert!(keys.movement().forward.abs() < f32::EPSILON);
    }

    #[test]
    fn clear_clicks_drops_leftover_attack() {
        let mut keys = Keys::default();
        let input = InputSettings::default();
        keys.apply_bind(&InputBind::new("key.mouse.left"), true, &input);
        assert!(keys.flags.on(KeyFlag::Attack) && keys.attack_clicks == 1);
        keys.clear_clicks();
        assert!(!keys.flags.on(KeyFlag::Attack) && keys.attack_clicks == 0);
        assert!(!keys.consume_attack());
    }
}
