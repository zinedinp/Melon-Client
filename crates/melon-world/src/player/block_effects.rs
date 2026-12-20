//! What the blocks and fluids around the player do to its motion after a move.

use super::PlayerState;
use crate::block_motion;
use crate::entity::movement::{bubble_column, currents};
use crate::fluid::FluidKind;
use crate::game_mode::Ability;
use crate::inside_blocks;
use crate::level::Level;
use crate::physics::{self, Aabb};
use crate::player::PlayerFlag;
use glam::DVec3;
use miraculix::cast::Cast;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockStateId};

/// `WebBlock`, `SweetBerryBushBlock` and `PowderSnowBlock`'s slowdowns.
const COBWEB: DVec3 = DVec3::new(0.25, 0.05_f32 as f64, 0.25);
/// `WebBlock`'s slowdown under `WEAVING`.
const COBWEB_WEAVING: DVec3 = DVec3::new(0.5, 0.25, 0.5);
const BERRY_BUSH: DVec3 = DVec3::new(0.8_f32 as f64, 0.75, 0.8_f32 as f64);
const POWDER_SNOW: DVec3 = DVec3::new(0.9_f32 as f64, 1.5, 0.9_f32 as f64);

/// `EntityFluidInteraction.getFluidHeight`: how far water and lava reach
/// above the feet, `0` outside them. Only cells whose fluid reaches the
/// feet count, so a thin flowing layer under a jump is no water.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct FluidHeights {
    pub water: f64,
    pub lava: f64,
}

impl FluidHeights {
    /// `Entity.isInWater`.
    pub(super) fn in_water(self) -> bool {
        self.water > 0.0
    }

    /// `Entity.isInLava`.
    pub(super) fn in_lava(self) -> bool {
        self.lava > 0.0
    }

    /// The fluid `LivingEntity.travelInFluid` moves through: water wins.
    pub(super) fn travel_fluid(self) -> Option<FluidKind> {
        if self.in_water() {
            Some(FluidKind::Water)
        } else if self.in_lava() {
            Some(FluidKind::Lava)
        } else {
            None
        }
    }
}

fn block_of(level: &Level, cell: (i32, i32, i32)) -> &'static Block {
    let id = physics::block_at(level, cell.0, cell.1, cell.2);
    Block::from_state_id(BlockStateId::new_or_air(id))
}

/// `HoneyBlock.isSlidingDown` and `doSlideMovement` on `velocity`.
pub(super) fn honey_slide(
    velocity: DVec3,
    feet: DVec3,
    width: f64,
    cell: (i32, i32, i32),
    on_ground: bool,
) -> Option<DVec3> {
    let old_dy = |d: f64| d / f64::from(0.98_f32) + 0.08;
    let new_dy = |d: f64| (d - 0.08) * f64::from(0.98_f32);
    if on_ground || feet.y > f64::from(cell.1) + 0.9375 - 1.0e-7 || old_dy(velocity.y) >= -0.08 {
        return None;
    }
    let reach = 0.4375 + width / 2.0;
    let dx = (f64::from(cell.0) + 0.5 - feet.x).abs() + 1.0e-7;
    let dz = (f64::from(cell.2) + 0.5 - feet.z).abs() + 1.0e-7;
    if dx <= reach && dz <= reach {
        return None;
    }
    let mut v = velocity;
    if old_dy(v.y) < -0.13 {
        let f = -0.05 / old_dy(v.y);
        v.x *= f;
        v.z *= f;
    }
    v.y = new_dy(-0.05);
    Some(v)
}

impl PlayerState {
    /// `Entity.updateFluidInteraction`: how deep the player stands in water
    /// and lava, and their summed push (`applyCurrentsTo`; `isPushedByFluid`: not while flying).
    pub(super) fn update_fluid_interaction(&mut self, level: &Level) -> FluidHeights {
        let region = self.bounding_box().deflate(0.001);
        let feet_y = self.bounding_box().min.y;
        let mut heights = FluidHeights::default();
        let mut impulse = DVec3::ZERO;
        let mut in_fluid = false;
        for kind in [FluidKind::Water, FluidKind::Lava] {
            let current = physics::fluid_current(level, &region, feet_y, kind);
            match kind {
                FluidKind::Water => heights.water = current.height,
                FluidKind::Lava => heights.lava = current.height,
            }
            if current.count > 0 {
                in_fluid = true;
                let scale = currents::flow_scale(kind, self.flags.on(PlayerFlag::FastLava));
                impulse += currents::fluid_impulse(current.flow, current.count, scale, true);
            }
        }
        if in_fluid && !self.abilities.flags.on(Ability::Flying) {
            self.velocity += currents::with_min_push(self.velocity, impulse);
        }
        heights
    }

    /// `Entity.applyEffectsFromBlocks`: `stepOn` of the block underfoot,
    /// then `entityInside` of each block the box passed through this tick.
    pub(super) fn apply_block_effects(&mut self, level: &Level, shift: bool) {
        let moves = self.movements.take_final(self.prev_feet, self.feet);
        if self.flags.on(PlayerFlag::Spectator) {
            return;
        }
        // `SlimeBlock.stepOn`, unless `isSteppingCarefully`.
        if self.flags.on(PlayerFlag::OnGround)
            && !shift
            && block_motion::block_underfoot(level, self.feet, self.support.block)
                == &Block::SLIME_BLOCK
        {
            slime_step(&mut self.velocity);
        }
        let (width, height) = (self.box_width(), self.box_height());
        let feet_cell = cell_of(self.feet);
        let mut stuck = None;
        let mut touched_water = false;
        inside_blocks::check_inside_blocks(
            &moves,
            width,
            height,
            &mut |cell, from, to, at_target| {
                let block = block_of(level, cell);
                let body = Aabb::at_feet(from, width, height);
                // `collidedWithFluid`, for `visitedFluidDuringMovement`.
                let in_fluid = water_box(level, cell)
                    .is_some_and(|water| inside_blocks::collided_along(&body, to - from, &[water]));
                touched_water |= in_fluid;
                let cell_box = Aabb {
                    min: DVec3::new(f64::from(cell.0), f64::from(cell.1), f64::from(cell.2)),
                    max: DVec3::new(
                        f64::from(cell.0 + 1),
                        f64::from(cell.1 + 1),
                        f64::from(cell.2 + 1),
                    ),
                };
                // `getEntityInsideCollisionShape`: the whole cell, but for falling into powder snow.
                let shape = if block == &Block::POWDER_SNOW && self.fall_distance > 2.5 {
                    Aabb {
                        max: DVec3::new(
                            cell_box.max.x,
                            cell_box.min.y + f64::from(0.9_f32),
                            cell_box.max.z,
                        ),
                        ..cell_box
                    }
                } else {
                    cell_box
                };
                if shape != cell_box && !inside_blocks::collided_along(&body, to - from, &[shape]) {
                    return in_fluid;
                }
                let precise = from.distance_squared(to) > 0.999_990_000_000_252_6_f64.powi(2)
                    || at_target.intersects(&cell_box);
                self.block_inside(level, block, cell, feet_cell, precise, &mut stuck);
                // `onInsideBlock`: `FALL_DAMAGE_RESETTING` when the feet pass through it.
                if block.has_tag(&tag::Block::MINECRAFT_FALL_DAMAGE_RESETTING)
                    && center_passes(&shape, from, to)
                {
                    self.fall_distance = 0.0;
                }
                true
            },
        );
        // `Player.makeStuckInBlock`: not while flying.
        if let Some(multiplier) = stuck
            && !self.abilities.flags.on(Ability::Flying)
        {
            self.stuck = multiplier;
            self.fall_distance = 0.0;
        }
        self.update_fall_distance(&moves, touched_water);
    }

    /// `Entity.updateFallDistanceAndCheckFallDamage` over the tick's moves,
    /// after the blocks had their say: water stops a fall, lava halves it.
    fn update_fall_distance(&mut self, moves: &[inside_blocks::Movement], touched_water: bool) {
        let dy: f64 = moves.iter().map(|m| m.to.y - m.from.y).sum();
        if dy < 0.0 {
            self.fall_distance -= dy;
        }
        // `EntityFluidInteraction.getFallDistanceMultiplier`.
        if touched_water || self.flags.on(PlayerFlag::InWater) {
            self.fall_distance = 0.0;
        } else if self.flags.on(PlayerFlag::InLava) {
            self.fall_distance *= 0.5;
        }
        // `checkFallDamage`.
        if self.flags.on(PlayerFlag::OnGround) {
            if self.fall_distance > 0.0 {
                self.landed_fall = Some(self.fall_distance);
            }
            self.fall_distance = 0.0;
        }
    }

    /// One block's `entityInside`.
    fn block_inside(
        &mut self,
        level: &Level,
        block: &Block,
        cell: (i32, i32, i32),
        feet_cell: (i32, i32, i32),
        precise: bool,
        stuck: &mut Option<DVec3>,
    ) {
        let flying = self.abilities.flags.on(Ability::Flying);
        if block == &Block::COBWEB {
            *stuck = Some(if self.flags.on(PlayerFlag::Weaving) {
                COBWEB_WEAVING
            } else {
                COBWEB
            });
        } else if block == &Block::SWEET_BERRY_BUSH {
            *stuck = Some(BERRY_BUSH);
        } else if block == &Block::POWDER_SNOW {
            // `getInBlockState`: only the snow the feet are in.
            if block_of(level, feet_cell) == &Block::POWDER_SNOW {
                *stuck = Some(POWDER_SNOW);
            }
        } else if block == &Block::HONEY_BLOCK {
            if let Some(v) = honey_slide(
                self.velocity,
                self.feet,
                self.box_width(),
                cell,
                self.flags.on(PlayerFlag::OnGround),
            ) {
                self.velocity = v;
                self.fall_distance = 0.0;
            }
        } else if precise
            && !flying
            && let Some((drag_down, nothing_above)) = bubble_column::column_at(level, cell)
        {
            // `Player.onAboveBubbleColumn` / `onInsideBubbleColumn`: not while flying.
            if nothing_above {
                self.velocity.y = if drag_down {
                    (self.velocity.y - 0.03).max(-0.9)
                } else {
                    (self.velocity.y + 0.1).min(1.8)
                };
            } else {
                bubble_column::inside(&mut self.velocity, drag_down);
            }
        }
    }
}

/// `FluidState.getAABB` of the water in a cell, if it holds any.
fn water_box(level: &Level, cell: (i32, i32, i32)) -> Option<Aabb> {
    let fluid = crate::fluid::fluid_of(physics::block_at(level, cell.0, cell.1, cell.2))
        .filter(|f| f.kind == FluidKind::Water)?;
    let min = DVec3::new(f64::from(cell.0), f64::from(cell.1), f64::from(cell.2));
    Some(Aabb {
        min,
        max: DVec3::new(
            min.x + 1.0,
            physics::fluid_top(level, cell, fluid),
            min.z + 1.0,
        ),
    })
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

/// `VoxelShape.clip` for one box: whether the segment starts in it or enters it.
fn center_passes(shape: &Aabb, from: DVec3, to: DVec3) -> bool {
    let d = to - from;
    if d.length_squared() < 1.0e-7 {
        return false;
    }
    let probe = from + d * 0.001;
    (0..3).all(|i| probe[i] >= shape.min[i] && probe[i] < shape.max[i])
        || inside_blocks::clip(shape.min, shape.max, from, to).is_some()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honey_slows_a_falling_player_at_its_side_but_not_one_standing_on_it() {
        let falling = DVec3::new(0.1, -0.5, 0.0);
        let cell = (0, 64, 0);
        let out = honey_slide(falling, DVec3::new(0.5 + 0.8, 64.5, 0.5), 0.6, cell, false);
        let v = out.expect("slides");
        assert!((v.y - (-0.05 - 0.08) * 0.98).abs() < 1e-6);
        assert!(v.x < 0.1);
        assert!(honey_slide(falling, DVec3::new(0.5, 64.5, 0.5), 0.6, cell, false).is_none());
        assert!(honey_slide(falling, DVec3::new(1.3, 64.5, 0.5), 0.6, cell, true).is_none());
    }
}
