//! `Entity.applyEffectsFromBlocks` for a steered vehicle: what it stands
//! on, then the blocks its box passed through this tick
//! (`checkInsideBlocks`, swept along the moves).

use glam::DVec3;
use pumpkin_data::{Block, BlockStateId};

use super::{Body, bubble_column};
use crate::block_motion;
use crate::inside_blocks::{self, Movement};
use crate::level::Level;
use crate::physics::{self, Aabb};
use miraculix::cast::Cast;

/// `WebBlock`, `SweetBerryBushBlock` and `PowderSnowBlock`'s
/// `makeStuckInBlock` slowdowns; the `F` floats widened to doubles.
const COBWEB: DVec3 = DVec3::new(0.25, 0.050_000_000_745_058_06, 0.25);
const BERRY_BUSH: DVec3 = DVec3::new(0.800_000_011_920_929, 0.75, 0.800_000_011_920_929);
const POWDER_SNOW: DVec3 = DVec3::new(0.899_999_976_158_142_1, 1.5, 0.899_999_976_158_142_1);

/// Who feels the blocks: a boat, a living mob or a projectile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Feeler {
    /// `AbstractBoat`: a bubble column's top moves nothing on the client.
    Boat,
    /// A `LivingEntity`.
    Living,
    /// A `Projectile`: bubble columns push it by fixed steps.
    Projectile,
}

/// `stepOn` of the block underfoot, then `entityInside` of each block the
/// box passed through along `moves`; a block it gets stuck in sets
/// `stuck` (`stuckSpeedMultiplier`) for the next move. Returns how many
/// bubble column tops it passed (`onAboveBubbleColumn`).
pub(crate) fn apply(
    level: &Level,
    body: &mut Body,
    stuck: &mut DVec3,
    moves: &[Movement],
    feeler: Feeler,
) -> u32 {
    if body.on_ground
        && block_motion::block_underfoot(level, body.pos, body.support.block) == &Block::SLIME_BLOCK
    {
        slime_step(&mut body.velocity);
    }
    let feet = cell_of(body.pos);
    let mut above = 0;
    inside_blocks::check_inside_blocks(
        moves,
        body.width,
        body.height,
        &mut |cell, from, to, at_target| {
            let block = block_of(level, cell);
            let cell_box = Aabb {
                min: DVec3::new(f64::from(cell.0), f64::from(cell.1), f64::from(cell.2)),
                max: DVec3::new(
                    f64::from(cell.0 + 1),
                    f64::from(cell.1 + 1),
                    f64::from(cell.2 + 1),
                ),
            };
            let precise = from.distance_squared(to) > 0.999_990_000_000_252_6_f64.powi(2)
                || at_target.intersects(&cell_box);
            if block == &Block::COBWEB {
                *stuck = COBWEB;
            } else if block == &Block::SWEET_BERRY_BUSH && feeler == Feeler::Living {
                *stuck = BERRY_BUSH;
            } else if block == &Block::POWDER_SNOW {
                // A living one only by the snow its feet are in (`getInBlockState`).
                if feeler != Feeler::Living || block_of(level, feet) == &Block::POWDER_SNOW {
                    *stuck = POWDER_SNOW;
                }
            } else if block == &Block::HONEY_BLOCK {
                honey_slide(body, cell);
            } else if precise
                && let Some((drag_down, nothing_above)) = bubble_column::column_at(level, cell)
            {
                match (feeler, nothing_above) {
                    (Feeler::Projectile, _) => {
                        bubble_column::projectile(&mut body.velocity, drag_down, nothing_above);
                    }
                    (_, false) => bubble_column::inside(&mut body.velocity, drag_down),
                    (Feeler::Boat, true) => above += 1,
                    (Feeler::Living, true) => bubble_column::above(&mut body.velocity, drag_down),
                }
            }
            true
        },
    );
    above
}

fn block_of(level: &Level, cell: (i32, i32, i32)) -> &'static Block {
    let id = physics::block_at(level, cell.0, cell.1, cell.2);
    Block::from_state_id(BlockStateId::new_or_air(id))
}

/// The cell holding `at`.
fn cell_of(at: DVec3) -> (i32, i32, i32) {
    let c = at.floor();
    (
        c.x.saturating_as::<i32>(),
        c.y.saturating_as::<i32>(),
        c.z.saturating_as::<i32>(),
    )
}

/// `SlimeBlock.stepOn`.
fn slime_step(velocity: &mut DVec3) {
    let dy = velocity.y.abs();
    if dy < 0.1 {
        let scale = 0.4 + dy * 0.2;
        velocity.x *= scale;
        velocity.z *= scale;
    }
}

/// `HoneyBlock.isSlidingDown` and `doSlideMovement`.
fn honey_slide(body: &mut Body, (x, y, z): (i32, i32, i32)) {
    let old_dy = |d: f64| d / f64::from(0.98_f32) + 0.08;
    let new_dy = |d: f64| (d - 0.08) * f64::from(0.98_f32);
    let v = body.velocity;
    if body.on_ground || body.pos.y > f64::from(y) + 0.9375 - 1.0e-7 || old_dy(v.y) >= -0.08 {
        return;
    }
    let reach = 0.4375 + body.width / 2.0;
    let dx = (f64::from(x) + 0.5 - body.pos.x).abs() + 1.0e-7;
    let dz = (f64::from(z) + 0.5 - body.pos.z).abs() + 1.0e-7;
    if dx <= reach && dz <= reach {
        return;
    }
    let factor = if old_dy(v.y) < -0.13 {
        -0.05 / old_dy(v.y)
    } else {
        1.0
    };
    body.velocity = DVec3::new(v.x * factor, new_dy(-0.05), v.z * factor);
}
