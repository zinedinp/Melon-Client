//! The vehicles the local player steers, as vanilla's client moves an
//! entity it is `isLocalInstanceAuthoritative` for: one file per island
//! (the vehicle kinds, and the parts of `Entity` they share).

pub(crate) mod block_effects;
pub mod boat;
pub mod boat_wobble;
pub mod bubble_column;
pub(crate) mod camel;
pub(crate) mod collision;
pub(crate) mod currents;
pub mod fishing_hook;
pub(crate) mod happy_ghast;
pub(crate) mod horse;
pub mod item_steering;
pub mod living;
pub mod mount;
pub(crate) mod mover;
pub(crate) mod nautilus;
pub(crate) mod pig;
pub mod rider;
pub(crate) mod strider;

use glam::DVec3;

use crate::level::Level;
use crate::physics::{Aabb, Support};

/// What a steered vehicle moves through this tick.
#[derive(Clone, Copy)]
pub(crate) struct Surroundings<'a> {
    pub level: &'a Level,
    /// The entity boxes and the world border it bumps into.
    pub colliders: &'a [Aabb],
    /// `EnvironmentAttributes.FAST_LAVA`: lava's currents push harder.
    pub fast_lava: bool,
    /// `Level.getMinY`.
    pub min_y: i32,
    /// `Level.getGameTime`, for a camel's pose clock.
    pub game_time: i64,
}

/// The part of a vehicle entity its movement reads and writes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Body {
    pub pos: DVec3,
    /// Vanilla's yaw, in degrees (0 faces south).
    pub yaw: f32,
    pub width: f64,
    pub height: f64,
    /// `deltaMovement`, blocks a tick.
    pub velocity: DVec3,
    pub on_ground: bool,
    /// `isNoGravity`.
    pub no_gravity: bool,
    /// `mainSupportingBlockPos`.
    pub support: Support,
}

impl Body {
    /// `getBoundingBox`.
    pub(crate) fn bounds(&self) -> Aabb {
        Aabb::at_feet(self.pos, self.width, self.height)
    }

    /// `Entity.getGravity`: `default`, none with `NoGravity`.
    pub(crate) fn gravity(&self, default: f64) -> f64 {
        if self.no_gravity { 0.0 } else { default }
    }
}
