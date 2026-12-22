//! Riding pipe: collect how the vehicle steers, drive it, seat the rider,
//! then tell the server.

use super::{InWorld, controls, melon_yaw};
use melon_core::bits::Bits;
use melon_gui::hud::StatusFlag;
use melon_gui::text::StyledText;
use melon_net::play::game::{InputKey, PlayerCommand, PlayerInput};
use melon_settings::input::Action;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::movement::boat::{BoatInput, BoatKey};
use melon_world::entity::movement::living::RiderInput;
use melon_world::entity::movement::rider;
use melon_world::entity::ride::{Control, JumpCharge, Steering};
use melon_world::entity::tracker::{DriveInput, DriveWorld};
use melon_world::inventory::OFFHAND_SLOT;
use melon_world::player::MoveInput;

/// What riding keeps between ticks.
#[derive(Default)]
pub(super) struct RideState {
    pub jump: JumpCharge,
    /// Last tick's movement keys: a horse ticks before its rider, so it
    /// reads the rider's `xxa`/`zza` from the tick before.
    last_move: MoveInput,
    /// The player got on something: the next tick shows how to get off.
    announce_mount: bool,
}

impl InWorld {
    /// How the vehicle takes the player's keys; `None` on foot.
    pub(super) fn steering(&self) -> Option<Steering> {
        let main = self.inventory.selected_stack();
        let off = &self.inventory.slots()[OFFHAND_SLOT];
        self.entities.own_steering(main, off)
    }

    /// Whether the inventory key opens the mount's inventory instead of the player's.
    pub(super) fn rides_with_inventory(&self) -> bool {
        self.entities
            .own_vehicle_kind()
            .is_some_and(|kind| kind.is_equine() || kind == EntityKind::Nautilus)
    }

    /// `Keybinds` while riding.
    pub(super) fn open_mount_inventory(&self) {
        self.joined
            .session
            .send_player_command(PlayerCommand::OpenInventory);
    }

    /// One riding tick, after the entities have moved: steer the vehicle,
    /// seat the rider on it, then the jump charge and the paddles.
    pub(super) fn tick_ride(
        &mut self,
        input: MoveInput,
        presses: PlayerInput,
        ui: &controls::WorldContext,
    ) {
        let steering = self.steering();
        // `LocalPlayer.rideTick`; `removeVehicle` clears it off a vehicle.
        self.hands.busy = steering == Some(Steering::Paddles)
            && [
                InputKey::Left,
                InputKey::Right,
                InputKey::Forward,
                InputKey::Backward,
            ]
            .into_iter()
            .any(|key| presses.on(key));
        self.drive_vehicle(presses, steering);
        let riding = self.seat_on_vehicle(steering);
        self.send_ride_packets(input, riding, ui.config.input.sprint_window);
        self.ride.last_move = input;
        if std::mem::take(&mut self.ride.announce_mount) {
            self.announce_mount(ui);
        }
    }

    /// The vehicle's own motion from the rider's keys: a boat's paddles or
    /// a ridden mob's walk. A vehicle carried along is the server's.
    fn drive_vehicle(&mut self, presses: PlayerInput, steering: Option<Steering>) {
        let drive = steering.and_then(|steering| {
            let controls = steering.controls();
            match steering {
                Steering::Carried => None,
                Steering::Paddles => {
                    let key = |control: Control, key: InputKey| {
                        controls.keys.on(control) && presses.on(key)
                    };
                    Some(DriveInput::Boat(BoatInput {
                        keys: Bits::NONE
                            .with(BoatKey::Left, key(Control::Left, InputKey::Left))
                            .with(BoatKey::Right, key(Control::Right, InputKey::Right))
                            .with(BoatKey::Up, key(Control::Forward, InputKey::Forward))
                            .with(BoatKey::Down, key(Control::Back, InputKey::Backward)),
                    }))
                }
                _ => {
                    // The rider's `xxa`, `zza` and `jumping` are a tick old.
                    let keys = controls.filter(self.ride.last_move);
                    let look = (self.player.y_rot(), self.player.pitch());
                    let mut rider = RiderInput::from_keys(keys.forward, keys.strafe, look);
                    rider.jumping = keys.jump;
                    rider.sprinting = self.player.sprinting();
                    Some(DriveInput::Mob(rider))
                }
            }
        });
        let players = &self.players;
        let spectator = |uuid: uuid::Uuid| {
            players
                .get(&uuid)
                .is_some_and(|p| p.game_mode.is_spectator())
        };
        let world = DriveWorld {
            level: &self.level,
            border: &self.border,
            spectator: &spectator,
            fast_lava: self.level_info.dimension_type.fast_lava(),
            min_y: self.level_info.dimension_type.height.min_y,
            game_time: self.clocks.game_time(),
        };
        self.entities.drive(&world, drive);
    }

    /// The player stays on its seat (`Entity.positionRider`), turned by a
    /// boat. `None` when it rides nothing.
    fn seat_on_vehicle(&mut self, steering: Option<Steering>) -> Option<Steering> {
        let (Some(steering), Some(seat)) = (steering, self.entities.own_seat()) else {
            if self.player.riding() {
                self.player.dismount();
            }
            self.ride.jump.tick(false, false);
            self.status.jump_bar = None;
            return None;
        };
        let body = self.entities.own_vehicle_body().map(|b| b.map(melon_yaw));
        self.player.ride_tick(seat, body);
        self.turn_with_boat();
        Some(steering)
    }

    /// `AbstractBoat.positionRider`'s turn: the player turns with the boat.
    pub(super) fn turn_with_boat(&mut self) {
        if let Some(boat_yaw) = self.own_boat_yaw() {
            let turned = self.player.y_rot() + self.entities.driven_turn().unwrap_or(0.0);
            self.player.set_look(turned, self.player.pitch());
            self.clamp_look_to_boat_at(boat_yaw);
        }
    }

    /// `handleTeleportEntity`'s jump of what the player rides:
    /// `positionRider`, then `setOldPosAndRot`.
    pub(super) fn reseat_after_teleport(&mut self) {
        let Some(seat) = self.entities.own_seat() else {
            return;
        };
        let body = self.entities.own_vehicle_body().map(|b| b.map(melon_yaw));
        self.player.ride_tick(seat, body);
        self.turn_with_boat();
        self.player.set_old_pos_and_rot();
    }

    /// The yaw of the boat the player sits in, vanilla's way.
    fn own_boat_yaw(&self) -> Option<f32> {
        let vehicle = self.entities.get(self.entities.own_vehicle()?)?;
        (vehicle.kind == EntityKind::Boat).then(|| vehicle.yaw_degrees(1.0))
    }

    /// `AbstractBoat.onPassengerTurned`: the mouse turned the player in a boat.
    pub(super) fn clamp_look_to_boat(&mut self) {
        if let Some(boat_yaw) = self.own_boat_yaw() {
            self.clamp_look_to_boat_at(boat_yaw);
        }
    }

    /// `AbstractBoat.clampRotation`: the look and the look a tick ago move
    /// back within 105° of the boat together.
    fn clamp_look_to_boat_at(&mut self, boat_yaw: f32) {
        let yaw = self.player.y_rot();
        self.player
            .shift_y_rot(rider::clamp_to_boat(yaw, boat_yaw) - yaw);
    }

    /// `handleSetEntityPassengersPacket` for the local player getting on:
    /// in a boat it faces the boat's way, and how to get off is shown.
    pub(super) fn mounted(&mut self, kind: EntityKind, yaw: f32) {
        self.player.start_riding();
        self.start_riding_sounds();
        if kind == EntityKind::Boat {
            self.player.set_look(yaw, self.player.pitch());
            self.player.set_old_rot();
        }
        self.ride.announce_mount = true;
    }

    /// The `mount.onboard` (or a cushion's `mount.sit`) overlay message.
    fn announce_mount(&mut self, ui: &controls::WorldContext) {
        let key = ui.config.input.binds.get(Action::Sneak).label(ui.lang);
        let message = if self.entities.own_vehicle_kind() == Some(EntityKind::Cushion) {
            "mount.sit"
        } else {
            "mount.onboard"
        };
        let text = ui.lang.format(message, &[key.as_ref()]);
        self.hud.set_overlay_message(StyledText::plain(&text));
    }

    /// Jump charge and paddle packets, the sprint, then the HUD's jump bar.
    fn send_ride_packets(&mut self, input: MoveInput, steering: Option<Steering>, window: u8) {
        let Some(steering) = steering else {
            return;
        };
        let keys = steering.controls().filter(input);
        let cooldown = self.entities.jump_cooldown(self.clocks.game_time());
        let jumps = steering.charges_jump() && cooldown == Some(0);
        if let Some(strength) = self.ride.jump.tick(keys.jump, jumps) {
            self.entities.mount_jump(strength);
            self.joined
                .session
                .send_player_command_with(PlayerCommand::StartRidingJump, strength);
        }
        // `AbstractBoat.tick` sends the paddles every tick it steers the
        // boat, ahead of the move; a server reads them as the rowing.
        if let Some((left, right)) = self.entities.driven_vehicle().and_then(|v| v.paddles) {
            self.joined.session.send_paddle_boat(left, right);
        }
        self.ride_step(input, window);
        self.status.jump_bar = cooldown.map(|_| self.ride.jump.scale());
        self.status
            .flags
            .set(StatusFlag::JumpCooldown, cooldown.is_some_and(|c| c > 0));
    }

    /// `LocalPlayer.aiStep` for a passenger: only a camel it steers lets
    /// it run (`vehicleCanSprint`).
    fn ride_step(&mut self, input: MoveInput, window: u8) {
        let can_sprint = self.entities.driven_vehicle().is_some()
            && self
                .entities
                .own_vehicle_kind()
                .is_some_and(|kind| matches!(kind, EntityKind::Camel | EntityKind::CamelHusk));
        self.player
            .ride_step(input, &self.level, u32::from(window), can_sprint);
    }
}
