//! What vanilla keeps on a rideable entity itself, so it outlasts a ride
//! and a change of rider: a boat's last keys, a mob's boost, dash and jump
//! state, the effects the server sends its rider.

use super::boat::BoatInput;
use super::boat_wobble::Wobble;
use super::item_steering::ItemSteering;
use super::living::Effects;

/// A rideable entity's client-side state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mount {
    /// `AbstractBoat.inputLeft` and the rest.
    pub(crate) boat_input: BoatInput,
    /// A boat's bubble column tilt.
    pub(crate) wobble: Wobble,
    /// A pig's or strider's `ItemBasedSteering`.
    pub(crate) steering: ItemSteering,
    /// A camel's or nautilus's `dashCooldown`.
    pub(crate) dash_cooldown: i32,
    /// `playerJumpPendingScale`, 0 when no jump waits.
    pub(crate) jump_pending: f32,
    /// `AbstractHorse.allowStandSliding`.
    pub(crate) allow_stand_sliding: bool,
    /// `AbstractHorse.standCounter`.
    pub(crate) stand_counter: i32,
    /// Its effects, as `LivingEntity.sendEffectToPassengers` tells its rider.
    pub(crate) effects: Effects,
    /// The attributes only riding reads.
    pub(crate) attributes: RideAttributes,
}

/// `FLYING_SPEED`, `GRAVITY`, `MOVEMENT_EFFICIENCY`, `WATER_MOVEMENT_EFFICIENCY`,
/// `FRICTION_MODIFIER` and `AIR_DRAG_MODIFIER`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RideAttributes {
    pub flying_speed: f32,
    pub gravity: f64,
    pub movement_efficiency: f32,
    pub water_movement_efficiency: f32,
    pub friction_modifier: f32,
    pub air_drag_modifier: f32,
    /// `CAMERA_DISTANCE`, for the rider's third-person view.
    pub camera_distance: f32,
}

impl Default for RideAttributes {
    /// The attributes' own defaults.
    fn default() -> Self {
        Self {
            flying_speed: 0.4,
            gravity: 0.08,
            movement_efficiency: 0.0,
            water_movement_efficiency: 0.0,
            friction_modifier: 1.0,
            air_drag_modifier: 1.0,
            camera_distance: 4.0,
        }
    }
}

impl Mount {
    /// A camel's or nautilus's `onSyncedDataUpdated(DASH)` past its first tick: `full` unless one runs.
    pub(crate) fn dash_synced(&mut self, full: i32) {
        if self.dash_cooldown == 0 {
            self.dash_cooldown = full;
        }
    }
}
