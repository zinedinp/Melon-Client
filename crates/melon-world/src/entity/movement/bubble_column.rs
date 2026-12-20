//! Bubble columns under a vehicle: the pull while inside one, and the
//! boat's surface lurch the server signals with an entity event.

use glam::DVec3;
use pumpkin_data::{Block, BlockStateId};

use crate::fluid;
use crate::level::Level;
use crate::particle::client::prop;
use crate::physics;

/// `AbstractBoat.tickBubbleColumn`'s entity event for a column that drags down.
pub const EVENT_DRAG_DOWN: u8 = 71;
/// Its event for a column that pushes up.
pub const EVENT_PUSH_UP: u8 = 72;

/// What `BubbleColumnBlock.entityInside` makes of the column at a cell:
/// whether it drags down, and whether nothing is above it (the entity is
/// at its top, `onAboveBubbleColumn`, rather than in it).
pub(crate) fn column_at(level: &Level, (x, y, z): (i32, i32, i32)) -> Option<(bool, bool)> {
    let state = physics::block_at(level, x, y, z);
    if Block::from_state_id(BlockStateId::new_or_air(state)) != &Block::BUBBLE_COLUMN {
        return None;
    }
    let drag_down = prop(state, "drag").as_deref() == Some("true");
    let above = physics::block_at(level, x, y + 1, z);
    let nothing_above = physics::block_shapes(level, (x, y + 1, z)).next().is_none()
        && fluid::fluid_of(above).is_none();
    Some((drag_down, nothing_above))
}

/// `Entity.handleOnInsideBubbleColumn`.
pub(crate) fn inside(velocity: &mut DVec3, drag_down: bool) {
    velocity.y = if drag_down {
        (velocity.y - 0.03).max(-0.3)
    } else {
        (velocity.y + 0.06).min(0.7)
    };
}

/// `Entity.handleOnAboveBubbleColumn`: at the column's top.
pub(crate) fn above(velocity: &mut DVec3, drag_down: bool) {
    velocity.y = if drag_down {
        (velocity.y - 0.03).max(-0.9)
    } else {
        (velocity.y + 0.1).min(1.8)
    };
}

/// `Projectile.onInsideBubbleColumn` and, at the top, `onAboveBubbleColumn`.
pub(crate) fn projectile(velocity: &mut DVec3, drag_down: bool, top: bool) {
    velocity.y += match (drag_down, top) {
        (true, _) => -0.03,
        (false, true) => 0.1,
        (false, false) => 0.06,
    };
}

/// `AbstractBoat.handleBubbleColumnEffect`.
#[must_use]
pub fn surface_effect(velocity: DVec3, drag_down: bool) -> DVec3 {
    if drag_down {
        velocity + DVec3::new(0.0, -0.7, 0.0)
    } else {
        DVec3::new(velocity.x, 0.6, velocity.z)
    }
}
