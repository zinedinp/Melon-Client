//! Pad actions while playing: the keys' effects (`keyboard.rs`), and what
//! only a pad has: analog movement, stick look, hotbar steps on the
//! bumpers, drop held for the whole stack, sprint until the stick lets go.

use std::time::{Duration, Instant};

use automatix::{Side, State};
use melon_gui::screen::ScreenAction;
use melon_settings::input::Action;
use melon_settings::input::pad::{PadAction, PadSettings, PadToggle};

use super::WorldContext;
use crate::game::InWorld;
use crate::game::keys::KeyFlag;

/// How long drop is held to throw the whole stack.
const DROP_STACK: Duration = Duration::from_millis(400);
/// The stick's forward push below which a sprint started on the pad ends.
const SPRINT_STOP: f32 = 0.2;
/// A stick pushed this far forward sprints by itself, with auto sprint on.
const AUTO_SPRINT: f32 = 0.95;
/// Looking up and down turns slower than left and right: the pitch spans
/// 180 degrees, the yaw 360.
const PITCH_SHARE: f32 = 0.6;

impl InWorld {
    /// A pad action pressed or let go while playing, no overlay open.
    pub fn pad_action(
        &mut self,
        action: PadAction,
        pressed: bool,
        now: Instant,
        ui: &WorldContext,
    ) -> ScreenAction {
        let pad = &ui.config.input.pad;
        let spectator = self.game_mode.current.is_spectator();
        match action {
            PadAction::Sneak if pad.toggles.on(PadToggle::ToggleSneak) => {
                if pressed {
                    self.keys.flags.flip(KeyFlag::Sneak);
                }
            }
            PadAction::Sprint => {
                // Bedrock: a click sprints until the stick lets go.
                if pressed && pad.toggles.on(PadToggle::ToggleSprint) {
                    self.keys.flags.flip(KeyFlag::Sprint);
                } else if pressed {
                    self.keys.flags.set(KeyFlag::Sprint, true);
                    self.keys.pad_sprint = true;
                }
            }
            PadAction::Drop if !spectator => {
                if pressed {
                    self.keys.pad_drop = Some(now);
                } else if self.keys.pad_drop.take().is_some() {
                    self.drop_selected(false);
                }
            }
            PadAction::HotbarPrev if pressed => self.scroll_hotbar(1.0),
            PadAction::HotbarNext if pressed => self.scroll_hotbar(-1.0),
            PadAction::Crafting if pressed => self.open_crafting(ui),
            _ => match action.action() {
                Some(
                    held @ (Action::Jump
                    | Action::Sneak
                    | Action::Use
                    | Action::Attack
                    | Action::PickItem
                    | Action::PlayerList),
                ) => self.keys.hold(held, pressed),
                Some(other) if pressed => self.play_action(other, ui),
                _ => {}
            },
        }
        ScreenAction::None
    }

    /// Once a frame: the pads' sticks move and turn the player while
    /// `playing`, and stand still otherwise.
    pub fn pad_frame(
        &mut self,
        state: &State,
        playing: bool,
        dt: f32,
        now: Instant,
        pad: &PadSettings,
    ) {
        if !playing {
            self.keys.pad_move = [0.0; 2];
            self.keys.pad_drop = None;
            return;
        }
        let [x, y] = state.stick(Side::Left);
        self.keys.pad_move = [x, -y];
        let forward = -y;
        if pad.toggles.on(PadToggle::AutoSprint) && forward >= AUTO_SPRINT {
            self.keys.flags.set(KeyFlag::Sprint, true);
            self.keys.pad_sprint = true;
        } else if self.keys.pad_sprint && forward < SPRINT_STOP {
            self.keys.flags.set(KeyFlag::Sprint, false);
            self.keys.pad_sprint = false;
        }

        let [lx, ly] = state.stick(Side::Right);
        let invert = if pad.toggles.on(PadToggle::InvertY) {
            -1.0
        } else {
            1.0
        };
        let yaw = lx * PadSettings::turn_speed(pad.look_x) * dt;
        let pitch = ly * invert * PadSettings::turn_speed(pad.look_y) * PITCH_SHARE * dt;
        if yaw != 0.0 || pitch != 0.0 {
            self.player.look(yaw, pitch);
            self.clamp_look_to_boat();
        }

        if self
            .keys
            .pad_drop
            .is_some_and(|since| now.duration_since(since) >= DROP_STACK)
        {
            self.keys.pad_drop = None;
            self.drop_selected(true);
        }
    }

    /// Bedrock's crafting button: the inventory, whose 2x2 grid and
    /// recipe book are Java's crafting without a table.
    fn open_crafting(&mut self, ui: &WorldContext) {
        self.play_action(Action::Inventory, ui);
    }
}
