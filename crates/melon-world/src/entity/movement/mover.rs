//! `Entity.move(MoverType.SELF, deltaMovement)` for a steered vehicle,
//! a boat or a ridden mob.

use glam::DVec3;

use super::{Body, Surroundings};
use crate::block_motion;
use crate::inside_blocks::{Movement, Movements};
use crate::physics;

/// `Mth.equal`.
fn same(a: f64, b: f64) -> bool {
    (b - a).abs() < 1.0e-5
}

/// How a kind of vehicle moves, where `Entity.move` asks it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rules {
    /// `maxUpStep`.
    pub step: f64,
    /// `getDefaultGravity`, for the bounce.
    pub gravity: f64,
    /// `getAirDrag`.
    pub air_drag: f64,
    /// A `LivingEntity`: a full bounce, and `MOVEMENT_EFFICIENCY` evens out the block's speed factor.
    pub living: bool,
    pub movement_efficiency: f32,
}

impl Rules {
    /// A boat: no step, no air drag.
    pub(crate) const fn boat(gravity: f64) -> Self {
        Self {
            step: 0.0,
            gravity,
            air_drag: 1.0,
            living: false,
            movement_efficiency: 0.0,
        }
    }
}

/// Moves `body` by its velocity against the blocks and colliders: the
/// stuck slowdown first (used up), then the bounce off what it hit and the
/// block's speed factor. The move goes into `movements` for the block
/// effects; returns whether it hit something sideways (`horizontalCollision`).
pub(crate) fn move_self(
    world: &Surroundings,
    body: &mut Body,
    stuck: &mut DVec3,
    movements: &mut Movements,
    rules: Rules,
) -> bool {
    let mut delta = body.velocity;
    if stuck.length_squared() > 1.0e-7 {
        delta *= *stuck;
        *stuck = DVec3::ZERO;
        body.velocity = DVec3::ZERO;
    }
    let moved = physics::collide(
        world.level,
        world.colliders,
        body.bounds(),
        delta,
        rules.step,
        body.on_ground,
    );
    let length = moved.length_squared();
    if length > 1.0e-7 || delta.length_squared() - length < 1.0e-7 {
        movements.push(Movement {
            from: body.pos,
            to: body.pos + moved,
            asked: Some(delta),
        });
        body.pos += moved;
    }
    let x_hit = !same(delta.x, moved.x);
    let z_hit = !same(delta.z, moved.z);
    #[expect(clippy::float_cmp, reason = "vanilla compares exactly")]
    let vertical_hit = delta.y != moved.y;
    let below = vertical_hit && delta.y < 0.0;
    body.on_ground = below;
    body.support = physics::update_support(
        world.level,
        &body.bounds(),
        body.pos,
        below,
        moved,
        body.support,
    );
    let moved_vertically = delta.y.abs() > 0.0;
    if moved_vertically && vertical_hit || x_hit || z_hit {
        let landed_on =
            below.then(|| block_motion::block_underfoot(world.level, body.pos, body.support.block));
        body.velocity = block_motion::restituted(
            body.velocity,
            moved.y,
            [x_hit, z_hit, vertical_hit],
            landed_on,
            false,
            (body.gravity(rules.gravity), rules.air_drag),
            rules.living,
        );
    }
    let factor = speed_factor(world, body, rules);
    body.velocity.x *= factor;
    body.velocity.z *= factor;
    x_hit || z_hit
}

/// `getBlockSpeedFactor`: `LivingEntity` lerps it to 1 by `MOVEMENT_EFFICIENCY`.
pub(crate) fn speed_factor(world: &Surroundings, body: &Body, rules: Rules) -> f64 {
    let base = block_motion::factor(
        world.level,
        body.pos,
        body.support.block,
        true,
        block_motion::speed_multiplier,
    );
    let factor = if rules.living {
        base + (1.0 - base) * rules.movement_efficiency
    } else {
        base
    };
    f64::from(factor)
}
