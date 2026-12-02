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
}

impl Keys {
    /// `KeyboardInput.tick`: the held keys as this tick's movement input.
    #[must_use]
    pub fn movement(&self) -> MoveInput {
        MoveInput {
            forward: impulse(
                self.flags.on(KeyFlag::Forward),
                self.flags.on(KeyFlag::Back),
            ),
            strafe: impulse(self.flags.on(KeyFlag::Right), self.flags.on(KeyFlag::Left)),
            jump: self.flags.on(KeyFlag::Jump),
            sprint: self.flags.on(KeyFlag::Sprint),
            sneak: self.flags.on(KeyFlag::Sneak),
        }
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
        let slot = match action {
            Action::Forward => &mut self.flags.on(KeyFlag::Forward),
            Action::Back => &mut self.flags.on(KeyFlag::Back),
            Action::Left => &mut self.flags.on(KeyFlag::Left),
            Action::Right => &mut self.flags.on(KeyFlag::Right),
            Action::Jump => &mut self.flags.on(KeyFlag::Jump),
            Action::Sprint => &mut self.flags.on(KeyFlag::Sprint),
            Action::Sneak => &mut self.flags.on(KeyFlag::Sneak),
            Action::SaveHotbar => &mut self.flags.on(KeyFlag::SaveHotbar),
            Action::LoadHotbar => &mut self.flags.on(KeyFlag::LoadHotbar),
            Action::PlayerList => &mut self.flags.on(KeyFlag::PlayerList),
            Action::Attack => &mut self.flags.on(KeyFlag::Attack),
            Action::Use => &mut self.flags.on(KeyFlag::UseItem),
            Action::PickItem => &mut self.flags.on(KeyFlag::PickItem),
            _ => return,
        };
        *slot = pressed;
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
