//! Riding pipe: collect how the vehicle steers, drive it, seat the rider,
//! then tell the server.

use super::{InWorld, melon_yaw, minecraft_yaw};
use melon_core::bits::Bits;
use melon_net::play::game::PlayerCommand;
use melon_world::entity::boat_sim::BoatInput;
use melon_world::entity::boat_sim::BoatKey;
use melon_world::entity::horse_sim::HorseInput;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::ride::{JumpCharge, Steering};
use melon_world::entity::tracker::DriveInput;
use melon_world::inventory::OFFHAND_SLOT;
use melon_world::player::MoveInput;

/// What riding keeps between ticks.
#[derive(Default)]
pub(super) struct RideState {
    pub jump: JumpCharge,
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
    pub(super) fn tick_ride(&mut self, input: MoveInput) {
        let steering = self.steering();
        self.drive_vehicle(input, steering);
        let riding = self.seat_on_vehicle(steering);
        self.send_ride_packets(input, riding);
    }

    /// The vehicle's own motion from the rider's keys: a boat's paddles or
    /// a horse's walk. Any other steering hands the vehicle back to the
    /// server.
    fn drive_vehicle(&mut self, input: MoveInput, steering: Option<Steering>) {
        let drive = steering.and_then(|steering| {
            let keys = steering.controls().filter(input);
            match steering {
                Steering::Paddles => Some(DriveInput::Boat(BoatInput {
                    keys: Bits::NONE
                        .with(BoatKey::Left, keys.strafe < 0.0)
                        .with(BoatKey::Right, keys.strafe > 0.0)
                        .with(BoatKey::Up, keys.forward > 0.0)
                        .with(BoatKey::Down, keys.forward < 0.0),
                })),
                Steering::Horse => Some(DriveInput::Horse(HorseInput::from_keys(
                    keys.forward,
                    keys.strafe,
                    minecraft_yaw(self.player.yaw()),
                    self.player.pitch() * 0.5,
                ))),
                _ => None,
            }
        });
        self.entities.drive(&self.level, drive);
    }

    /// The player stays on its seat (`Entity.positionRider`). `None` when
    /// it rides nothing.
    fn seat_on_vehicle(&mut self, steering: Option<Steering>) -> Option<Steering> {
        let (Some(steering), Some(seat)) = (steering, self.entities.own_seat()) else {
            if self.player.riding() {
                self.player.dismount();
            }
            self.ride.jump.tick(false, false);
            self.status.jump_bar = None;
            return None;
        };
        let body = self
            .entities
            .own_vehicle_body()
            .map(|(before, now)| (melon_yaw(before), melon_yaw(now)));
        self.player.ride_tick(seat, body);
        Some(steering)
    }

    /// Jump charge and paddle packets, then the HUD's jump bar.
    fn send_ride_packets(&mut self, input: MoveInput, steering: Option<Steering>) {
        let Some(steering) = steering else {
            return;
        };
        let keys = steering.controls().filter(input);
        if let Some(strength) = self.ride.jump.tick(keys.jump, steering.charges_jump()) {
            self.entities.horse_jump(strength);
            self.joined
                .session
                .send_player_command_with(PlayerCommand::StartRidingJump, strength);
        }
        // `AbstractBoat.tick` sends the paddles every tick it steers the
        // boat, ahead of the move; a server reads them as the rowing.
        if let Some((left, right)) = self.entities.driven_vehicle().and_then(|v| v.paddles) {
            self.joined.session.send_paddle_boat(left, right);
        }
        self.status.jump_bar = self.jump_bar();
    }

    /// The mount, if it is a horse-like one, for the HUD's jump bar.
    pub(super) fn jump_bar(&self) -> Option<f32> {
        let kind: EntityKind = self.entities.own_vehicle_kind()?;
        (kind.is_equine() && self.steering() == Some(Steering::Horse))
            .then(|| self.ride.jump.scale())
    }
}
