//! Vanilla `ClipContext` against block outline shapes, and the entity boxes.

use glam::DVec3;
use pumpkin_data::BlockStateId;
use pumpkin_data::block_properties::COLLISION_SHAPES;

use crate::level::Level;
use crate::physics::Aabb;
use crate::player::attack::AttackRange;
use miraculix::cast::Cast;

/// `Direction` on the wire: down, up, north, south, west, east.
pub const FACE_DOWN: u8 = 0;
pub(crate) const FACE_UP: u8 = 1;
pub(crate) const FACE_NORTH: u8 = 2;
pub(crate) const FACE_SOUTH: u8 = 3;
pub(crate) const FACE_WEST: u8 = 4;
pub(crate) const FACE_EAST: u8 = 5;

/// `BlockHitResult` for a block.
#[derive(Clone, Copy, Debug)]
pub struct BlockHit {
    pub pos: [i32; 3],
    pub face: u8,
    /// World-space hit point (`BlockHitResult.getLocation`).
    pub location: DVec3,
    /// The eye started inside this block.
    pub inside: bool,
}

/// `EntityHitResult`: the entity and where the ray entered its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntityHit {
    pub id: i32,
    pub location: DVec3,
}

/// `HitResult`, a miss being `None`.
#[derive(Clone, Copy, Debug)]
pub enum Hit {
    Block(BlockHit),
    Entity(EntityHit),
}

/// An entity the crosshair may pick (`EntitySelector.CAN_BE_PICKED`).
#[derive(Clone, Copy, Debug)]
pub struct Pickable {
    pub id: i32,
    /// `getBoundingBox`.
    pub bounds: Aabb,
    /// `getPickRadius`: how much bigger the box is to the crosshair.
    pub radius: f64,
    /// `canBePickedFromInside`.
    pub from_inside: bool,
    /// Its `getRootVehicle` is the picker's own.
    pub same_root: bool,
}

/// `LocalPlayer.pick`; `picker` is the picker's own bounding box.
pub fn pick(
    level: &Level,
    eye: DVec3,
    dir: DVec3,
    (block_range, entity_range): (f64, f64),
    picker: Aabb,
    candidates: impl IntoIterator<Item = Pickable>,
) -> Option<Hit> {
    let reach = block_range.max(entity_range);
    let block = clip_blocks(level, eye, eye + dir * reach);
    let block_distance_sq = block.map_or(reach * reach, |hit| hit.location.distance_squared(eye));
    let distance = block_distance_sq.sqrt();
    let end = eye + dir * distance;
    let area = picker.expand_towards(dir * distance).deflate(-1.0);
    let near = candidates
        .into_iter()
        .filter(|c| c.bounds.intersects(&area));
    match clip_entities(eye, end, near, block_distance_sq) {
        Some(entity) if entity.location.distance_squared(eye) < block_distance_sq => {
            (entity.location.distance_squared(eye) < entity_range * entity_range)
                .then_some(Hit::Entity(entity))
        }
        _ => block
            .filter(|hit| hit.location.distance_squared(eye) < block_range * block_range)
            .map(Hit::Block),
    }
}

/// `ProjectileUtil.getEntityHitResult`: the nearest box the segment
/// enters, one around `start` winning outright; the picker's own vehicle
/// and its passengers only once `start` is inside a box. Later ties win.
pub(crate) fn clip_entities(
    start: DVec3,
    end: DVec3,
    candidates: impl IntoIterator<Item = Pickable>,
    max_distance_sq: f64,
) -> Option<EntityHit> {
    let mut nearest = max_distance_sq;
    let mut hovered = None;
    for candidate in candidates {
        let bounds = candidate.bounds.deflate(-candidate.radius);
        let clip = clip_point(&bounds, start, end);
        if bounds.contains(start) {
            if nearest >= 0.0 && candidate.from_inside {
                hovered = Some(EntityHit {
                    id: candidate.id,
                    location: clip.unwrap_or(start),
                });
                nearest = 0.0;
            }
        } else if let Some(location) = clip {
            let distance_sq = start.distance_squared(location);
            let inside_hit = crate::same(nearest, 0.0);
            if distance_sq < nearest || inside_hit {
                let hit = EntityHit {
                    id: candidate.id,
                    location,
                };
                if !candidate.same_root {
                    hovered = Some(hit);
                    nearest = distance_sq;
                } else if inside_hit {
                    hovered = Some(hit);
                }
            }
        }
    }
    hovered
}

/// `AABB.clip`: where the segment enters the box, none from inside it.
fn clip_point(aabb: &Aabb, start: DVec3, end: DVec3) -> Option<DVec3> {
    let delta = end - start;
    let length = delta.length();
    if length < 1.0e-7 {
        return None;
    }
    let dir = delta / length;
    clip_aabb(aabb, start, dir, length)
        .filter(|&(_, _, inside)| !inside)
        .map(|(t, _, _)| start + dir * t)
}

/// `AttackRange.getClosesetHit` (`ProjectileUtil.getHitEntitiesAlong`):
/// along the look from the item's least to its most reach, stretched by
/// the player's motion that way, the nearest entity it passes, the
/// `hitbox_margin` around each box counting while nothing hides it;
/// else the block in the way. `None` is a miss.
pub fn attack_range_hit(
    level: &Level,
    eye: DVec3,
    look: DVec3,
    range: AttackRange,
    movement: DVec3,
    candidates: impl IntoIterator<Item = Pickable>,
) -> Option<Hit> {
    let from = eye + look * f64::from(range.min);
    let mut to = eye + look * (f64::from(range.max) + movement.dot(look).max(0.0));
    let block = clip_blocks(level, eye, to);
    if let Some(hit) = block {
        to = hit.location;
        if eye.distance_squared(to) < eye.distance_squared(from) {
            return Some(Hit::Block(hit));
        }
    }
    let margin = f64::from(range.hitbox_margin);
    let area = Aabb {
        min: from - DVec3::splat(margin / 2.0),
        max: from + DVec3::splat(margin / 2.0),
    }
    .expand_towards(to - from)
    .deflate(-1.0);
    let nearest = candidates
        .into_iter()
        .filter(|c| c.bounds.intersects(&area))
        .filter_map(|c| {
            let location = hit_along(level, &c.bounds, from, to, margin)?;
            Some(EntityHit { id: c.id, location })
        })
        .min_by(|a, b| {
            eye.distance_squared(a.location)
                .total_cmp(&eye.distance_squared(b.location))
        });
    match nearest {
        Some(entity) => Some(Hit::Entity(entity)),
        None => block.map(Hit::Block),
    }
}

/// `getManyEntityHitResult` for one box: `from` inside it, the segment
/// entering it, or entering its margin with a clear line to its centre,
/// the box's surface on that line then.
fn hit_along(level: &Level, bounds: &Aabb, from: DVec3, to: DVec3, margin: f64) -> Option<DVec3> {
    if bounds.contains(from) {
        return Some(from);
    }
    if let Some(exact) = clip_point(bounds, from, to) {
        return Some(exact);
    }
    if margin <= 0.0 {
        return None;
    }
    let outside = clip_point(&bounds.deflate(-margin), from, to)?;
    let center = (bounds.min + bounds.max) / 2.0;
    let towards = clip_blocks(level, outside, center).map_or(center, |hit| hit.location);
    clip_point(bounds, outside, towards)
}

impl BlockHit {
    /// The neighbouring cell `face` points into.
    #[must_use]
    pub fn neighbour(&self) -> [i32; 3] {
        let [x, y, z] = self.pos;
        match self.face {
            FACE_DOWN => [x, y - 1, z],
            FACE_UP => [x, y + 1, z],
            FACE_NORTH => [x, y, z - 1],
            FACE_SOUTH => [x, y, z + 1],
            FACE_WEST => [x - 1, y, z],
            FACE_EAST => [x + 1, y, z],
            _ => self.pos,
        }
    }

    /// Hit point relative to the block, for `USE_ITEM_ON`'s cursor.
    #[must_use]
    pub fn cursor(&self) -> [f32; 3] {
        [
            (self.location.x - f64::from(self.pos[0])).nearest_as::<f32>(),
            (self.location.y - f64::from(self.pos[1])).nearest_as::<f32>(),
            (self.location.z - f64::from(self.pos[2])).nearest_as::<f32>(),
        ]
    }
}

/// `BlockGetter.clip` with `ClipContext.Block.OUTLINE` and no fluid clip.
#[must_use]
pub fn clip_blocks(level: &Level, start: DVec3, end: DVec3) -> Option<BlockHit> {
    clip_blocks_where(level, start, end, |_| true, FluidClip::None)
}

/// `BlockGetter.clip` with `ClipContext.Fluid.ANY`: a fluid's own shape
/// (`FluidState.getShape`) stops the ray as well as the block's outline.
#[must_use]
pub fn clip_blocks_and_fluids(level: &Level, start: DVec3, end: DVec3) -> Option<BlockHit> {
    clip_blocks_where(level, start, end, |_| true, FluidClip::Any)
}

/// `BlockGetter.clip` with `ClipContext.Fluid.SOURCE_ONLY`: only a source
/// fluid's shape stops the ray, as a bucket or bottle aims.
#[must_use]
pub fn clip_blocks_and_sources(level: &Level, start: DVec3, end: DVec3) -> Option<BlockHit> {
    clip_blocks_where(level, start, end, |_| true, FluidClip::Source)
}

/// `ClipContext.Fluid`: which fluids stop the ray.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FluidClip {
    None,
    Source,
    Any,
}

/// `FluidState.getShape`: as high as the fluid, a whole block with the
/// same fluid above.
fn fluid_shape(level: &Level, (x, y, z): (i32, i32, i32), id: u16) -> Option<Aabb> {
    let fluid = crate::fluid::fluid_of(id)?;
    let above = level.block_state(x, y + 1, z).unwrap_or(0);
    let same_above = crate::fluid::fluid_of(above).is_some_and(|f| f.kind == fluid.kind);
    let height = if same_above {
        1.0
    } else {
        f64::from(fluid.own_height())
    };
    let origin = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    Some(Aabb {
        min: origin,
        max: origin + DVec3::new(1.0, height, 1.0),
    })
}

/// `Level.clip` with `ClipContext.Block.COLLIDER` and no fluid: where a
/// projectile's move from `start` to `end` first meets a collision box.
pub(crate) fn clip_colliders(level: &Level, start: DVec3, end: DVec3) -> Option<DVec3> {
    let delta = end - start;
    let length = delta.length();
    if length < 1.0e-7 {
        return None;
    }
    let dir = delta / length;
    let region = Aabb {
        min: start.min(end),
        max: start.max(end),
    }
    .deflate(-1.0e-7);
    crate::physics::block_boxes(level, &region)
        .iter()
        .filter_map(|aabb| clip_aabb(aabb, start, dir, length).map(|(t, _, _)| t))
        .min_by(f64::total_cmp)
        .map(|t| start + dir * t)
}

/// Sight for name tags.
pub fn clip_blocks_for_nametag(level: &Level, start: DVec3, end: DVec3) -> Option<BlockHit> {
    clip_blocks_where(level, start, end, occludes_name_tag, FluidClip::None)
}

fn occludes_name_tag(id: u16) -> bool {
    BlockStateId::new(id).is_none_or(|state| {
        !matches!(
            state.to_block().name,
            "barrier" | "light" | "structure_void"
        )
    })
}

fn clip_blocks_where(
    level: &Level,
    start: DVec3,
    end: DVec3,
    keep: impl Fn(u16) -> bool,
    fluids: FluidClip,
) -> Option<BlockHit> {
    let delta = end - start;
    let length = delta.length();
    if length < 1.0e-7 {
        return None;
    }
    let dir = delta / length;
    let mut cell = start.floor().as_ivec3();
    let step = dir.signum().as_ivec3();
    let t_delta = DVec3::new(axis_delta(dir.x), axis_delta(dir.y), axis_delta(dir.z));
    let next_boundary = |cell: i32, start: f64, dir: f64| {
        if dir > 0.0 {
            (f64::from(cell) + 1.0 - start) / dir
        } else if dir < 0.0 {
            (f64::from(cell) - start) / dir
        } else {
            f64::INFINITY
        }
    };
    let mut t_max = DVec3::new(
        next_boundary(cell.x, start.x, dir.x),
        next_boundary(cell.y, start.y, dir.y),
        next_boundary(cell.z, start.z, dir.z),
    );
    loop {
        let mut best: Option<(f64, BlockHit)> = None;
        let id = level.block_state(cell.x, cell.y, cell.z).unwrap_or(0);
        if keep(id) {
            let fluid = match fluids {
                FluidClip::None => None,
                FluidClip::Source
                    if !crate::fluid::fluid_of(id)
                        .is_some_and(crate::fluid::FluidState::is_source) =>
                {
                    None
                }
                FluidClip::Source | FluidClip::Any => {
                    fluid_shape(level, (cell.x, cell.y, cell.z), id)
                }
            };
            for aabb in outline_shapes(level, (cell.x, cell.y, cell.z)).chain(fluid) {
                if let Some((hit_t, face, inside)) = clip_aabb(&aabb, start, dir, length)
                    && best.is_none_or(|(best_t, _)| hit_t < best_t)
                {
                    best = Some((
                        hit_t,
                        BlockHit {
                            pos: cell.to_array(),
                            face,
                            location: start + dir * hit_t,
                            inside,
                        },
                    ));
                }
            }
        }
        if let Some((_, hit)) = best {
            return Some(hit);
        }
        let t = t_max.min_element();
        if t > length {
            return None;
        }
        if crate::same(t_max.x, t) {
            cell.x += step.x;
            t_max.x += t_delta.x;
        } else if crate::same(t_max.y, t) {
            cell.y += step.y;
            t_max.y += t_delta.y;
        } else {
            cell.z += step.z;
            t_max.z += t_delta.z;
        }
    }
}

/// How far along the ray one whole cell is on an axis.
fn axis_delta(dir: f64) -> f64 {
    if dir == 0.0 {
        f64::INFINITY
    } else {
        1.0 / dir.abs()
    }
}

/// The boxes of the block at `(x, y, z)` that the crosshair hits and the outline draws.
pub fn outline_shapes(level: &Level, (x, y, z): (i32, i32, i32)) -> impl Iterator<Item = Aabb> {
    let origin = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
    let id = level.block_state(x, y, z).unwrap_or(0);
    let origin = origin + crate::block::offset::shape_delta(id, x, z);
    BlockStateId::new(id)
        .filter(|id| id.as_u16() != 0)
        .into_iter()
        .flat_map(|state| state.to_state().outline_shapes.iter())
        .map(move |&shape| {
            let shape = COLLISION_SHAPES[usize::from(shape)];
            Aabb {
                min: origin + DVec3::new(shape.min.x, shape.min.y, shape.min.z),
                max: origin + DVec3::new(shape.max.x, shape.max.y, shape.max.z),
            }
        })
}

/// Ray from `start` along unit `dir`, up to `max_t`.
fn clip_aabb(aabb: &Aabb, start: DVec3, dir: DVec3, max_t: f64) -> Option<(f64, u8, bool)> {
    let mut t_enter = f64::NEG_INFINITY;
    let mut t_exit = f64::INFINITY;
    let mut enter_face = FACE_NORTH;
    for axis in 0..3 {
        let min = aabb.min[axis];
        let max = aabb.max[axis];
        let s = start[axis];
        let d = dir[axis];
        if d.abs() < 1.0e-8 {
            if s < min || s > max {
                return None;
            }
            continue;
        }
        let mut t1 = (min - s) / d;
        let mut t2 = (max - s) / d;
        let mut face = match axis {
            0 => FACE_WEST,
            1 => FACE_DOWN,
            _ => FACE_NORTH,
        };
        if t1 > t2 {
            std::mem::swap(&mut t1, &mut t2);
            face = match axis {
                0 => FACE_EAST,
                1 => FACE_UP,
                _ => FACE_SOUTH,
            };
        }
        if t1 > t_enter {
            t_enter = t1;
            enter_face = face;
        }
        t_exit = t_exit.min(t2);
        if t_enter > t_exit {
            return None;
        }
    }
    let inside = t_enter < 0.0 && t_exit > 0.0;
    let t = if inside { 0.0 } else { t_enter };
    if t >= 0.0 && t <= max_t && t_exit >= 0.0 {
        Some((t, enter_face, inside))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_the_front_of_a_unit_cube() {
        let cube = Aabb {
            min: DVec3::ZERO,
            max: DVec3::ONE,
        };
        let (t, face, inside) =
            clip_aabb(&cube, DVec3::new(0.5, 0.5, -1.0), DVec3::Z, 4.0).unwrap();
        assert!(!inside);
        assert_eq!(face, FACE_NORTH);
        assert!((t - 1.0).abs() < 1e-9);
    }

    #[test]
    fn grazing_a_corner_hits_the_block() {
        use crate::chunk::{Chunk, Section};
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        level.set_block([1, 64, 0], 1, false);
        let hit = clip_blocks(
            &level,
            DVec3::new(0.6, 64.5, 0.55),
            DVec3::new(2.6, 64.5, 2.55),
        )
        .expect("the corner is hit");
        assert_eq!(hit.pos, [1, 64, 0]);
        assert_eq!(hit.face, FACE_WEST);
    }

    /// A level with stone at each of `blocks`.
    fn level_with(blocks: &[[i32; 3]]) -> Level {
        use crate::chunk::{Chunk, Section};
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        for &pos in blocks {
            level.set_block(pos, 1, false);
        }
        level
    }

    /// The default `BLOCK_INTERACTION_RANGE` and `ENTITY_INTERACTION_RANGE`,
    /// and the latter with creative's modifier.
    const SURVIVAL_RANGE: f64 = 4.5;
    const SURVIVAL_ENTITY_RANGE: f64 = 3.0;
    const CREATIVE_ENTITY_RANGE: f64 = 5.0;

    /// Any entity with `bounds`.
    fn plain(id: i32, bounds: Aabb) -> Pickable {
        Pickable {
            id,
            bounds,
            radius: 0.0,
            from_inside: true,
            same_root: false,
        }
    }

    /// A pig-sized box standing at `x, 64, z`.
    fn pig_at(id: i32, x: f64, z: f64) -> Pickable {
        plain(id, Aabb::at_feet(DVec3::new(x, 64.0, z), 0.9, 0.9))
    }

    const EYE: DVec3 = DVec3::new(0.5, 64.5, 0.5);

    /// The picker's own box, its eye at `eye`.
    fn picker(eye: DVec3) -> Aabb {
        Aabb::at_feet(eye - DVec3::Y * 1.62, 0.6, 1.8)
    }

    fn look_east(level: &Level, boxes: Vec<Pickable>, entity_range: f64) -> Option<Hit> {
        pick(
            level,
            EYE,
            DVec3::X,
            (SURVIVAL_RANGE, entity_range),
            picker(EYE),
            boxes,
        )
    }

    #[test]
    fn a_barrier_does_not_hide_a_name_tag() {
        use crate::chunk::{Chunk, Section};
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let barrier = pumpkin_data::Block::BARRIER.default_state.id.as_u16();
        level.set_block([1, 64, 0], barrier, false);
        let start = DVec3::new(0.5, 64.5, 0.5);
        let end = DVec3::new(2.5, 64.5, 0.5);
        assert!(
            clip_blocks(&level, start, end).is_some(),
            "barriers still have an outline for picking"
        );
        assert!(
            clip_blocks_for_nametag(&level, start, end).is_none(),
            "invisible-render blocks write no depth in vanilla"
        );
    }

    #[test]
    fn a_mob_in_front_of_a_block_is_hit_instead() {
        let level = level_with(&[[4, 64, 0]]);
        let hit = look_east(&level, vec![pig_at(7, 2.5, 0.5)], SURVIVAL_ENTITY_RANGE);
        let Some(Hit::Entity(hit)) = hit else {
            panic!("{hit:?}");
        };
        assert_eq!(hit.id, 7);
        assert!((hit.location.x - 2.05).abs() < 1e-9, "{:?}", hit.location);
    }

    #[test]
    fn the_nearest_of_two_mobs_is_hit() {
        let level = level_with(&[]);
        let boxes = vec![pig_at(1, 2.8, 0.5), pig_at(2, 1.8, 0.5)];
        let hit = look_east(&level, boxes, SURVIVAL_ENTITY_RANGE);
        assert!(
            matches!(hit, Some(Hit::Entity(EntityHit { id: 2, .. }))),
            "{hit:?}"
        );
    }

    #[test]
    fn a_mob_behind_a_block_is_not_hit() {
        let level = level_with(&[[2, 64, 0]]);
        let hit = look_east(&level, vec![pig_at(7, 3.5, 0.5)], SURVIVAL_ENTITY_RANGE);
        assert!(
            matches!(
                hit,
                Some(Hit::Block(BlockHit {
                    pos: [2, 64, 0],
                    ..
                }))
            ),
            "{hit:?}"
        );
    }

    #[test]
    fn a_mob_out_of_reach_hides_the_block_behind_it() {
        let level = level_with(&[[4, 64, 0]]);
        let chicken = || {
            vec![plain(
                7,
                Aabb::at_feet(DVec3::new(3.75, 64.0, 0.5), 0.4, 0.7),
            )]
        };
        let survival = look_east(&level, chicken(), SURVIVAL_ENTITY_RANGE);
        assert!(survival.is_none(), "{survival:?}");
        let creative = look_east(&level, chicken(), CREATIVE_ENTITY_RANGE);
        assert!(matches!(creative, Some(Hit::Entity(_))), "{creative:?}");
    }

    #[test]
    fn a_mob_around_the_eye_is_hit() {
        let level = level_with(&[[3, 64, 0]]);
        let hit = look_east(&level, vec![pig_at(7, 0.5, 0.5)], SURVIVAL_ENTITY_RANGE);
        let Some(Hit::Entity(hit)) = hit else {
            panic!("{hit:?}");
        };
        assert_eq!(hit.id, 7);
        assert_eq!(hit.location, EYE);
    }

    #[test]
    fn water_in_a_waterlogged_block_is_not_clipped() {
        use pumpkin_data::Block;
        let slab = Block::OAK_SLAB.default_state.id;
        let wet = slab
            .to_state()
            .set_waterlogged(true)
            .expect("slabs hold water");
        let mut level = level_with(&[]);
        level.set_block([3, 64, 0], wet.id.as_u16(), false);
        let low = clip_blocks(
            &level,
            DVec3::new(0.5, 64.7, 0.5),
            DVec3::new(6.5, 64.7, 0.5),
        );
        assert!(low.is_none(), "{low:?}");
        let high = clip_blocks(
            &level,
            DVec3::new(0.5, 64.3, 0.5),
            DVec3::new(6.5, 64.3, 0.5),
        );
        assert_eq!(high.map(|h| h.pos), Some([3, 64, 0]));
    }

    /// `cargo test --lib -- --ignored pick_cost --nocapture`.
    #[test]
    #[ignore = "timing"]
    fn pick_cost() {
        use crate::chunk::{Chunk, Section};
        use pumpkin_data::Block;
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let slab = Block::OAK_SLAB.default_state.id.as_u16();
        let grass = Block::SHORT_GRASS.default_state.id.as_u16();
        for x in 0..16 {
            for z in 0..16 {
                for y in 60..64 {
                    level.set_block([x, y, z], 1, false);
                }
                let top = if (x + z) % 3 == 0 { slab } else { grass };
                level.set_block([x, 64, z], top, false);
            }
        }
        let boxes: Vec<Pickable> = (0..300)
            .map(|i| {
                pig_at(
                    i,
                    2.0 + f64::from(i % 20) * 3.0,
                    2.0 + f64::from(i / 20) * 3.0,
                )
            })
            .collect();
        let eye = DVec3::new(8.0, 66.0, 8.0);
        let rounds = 200_000;
        let started = std::time::Instant::now();
        let mut hits = 0;
        for i in 0..rounds {
            let yaw = f64::from(i) * 0.37;
            let pitch = (f64::from(i % 90) - 60.0).to_radians();
            let dir = DVec3::new(
                -yaw.sin() * pitch.cos(),
                -pitch.sin(),
                yaw.cos() * pitch.cos(),
            );
            hits += usize::from(
                pick(
                    &level,
                    eye,
                    dir,
                    (SURVIVAL_RANGE, SURVIVAL_ENTITY_RANGE),
                    picker(eye),
                    boxes.iter().copied(),
                )
                .is_some(),
            );
        }
        let each = started.elapsed() / rounds;
        println!("pick: {each:?} each, {hits} of {rounds} hit");
    }

    #[test]
    fn a_look_from_inside_an_entity_hits_it() {
        let box_ = Aabb {
            min: DVec3::new(-1.0, 0.0, -1.0),
            max: DVec3::new(1.0, 2.0, 1.0),
        };
        let hit = clip_entities(
            DVec3::new(0.0, 1.0, 0.0),
            DVec3::new(0.0, 1.0, 4.0),
            [plain(7, box_)],
            16.0,
        )
        .unwrap();
        assert_eq!(hit.id, 7);
        assert_eq!(hit.location, DVec3::new(0.0, 1.0, 0.0));
    }

    #[test]
    fn a_fireball_is_picked_a_block_wide_and_the_own_boat_only_from_inside() {
        let level = level_with(&[]);
        let fireball = Pickable {
            radius: 1.0,
            ..plain(3, Aabb::at_feet(DVec3::new(2.5, 64.25, 1.6), 0.5, 0.5))
        };
        let hit = look_east(&level, vec![fireball], SURVIVAL_ENTITY_RANGE);
        assert!(
            matches!(hit, Some(Hit::Entity(EntityHit { id: 3, .. }))),
            "{hit:?}"
        );
        let boat = Pickable {
            same_root: true,
            ..pig_at(4, 2.0, 0.5)
        };
        let hit = look_east(&level, vec![boat], SURVIVAL_ENTITY_RANGE);
        assert!(hit.is_none(), "{hit:?}");
        let around = plain(5, Aabb::at_feet(DVec3::new(0.5, 64.0, 0.5), 2.0, 2.0));
        let hit = look_east(&level, vec![around, boat], SURVIVAL_ENTITY_RANGE);
        assert!(
            matches!(hit, Some(Hit::Entity(EntityHit { id: 4, .. }))),
            "{hit:?}"
        );
    }

    #[test]
    fn neighbour_follows_the_face() {
        let hit = BlockHit {
            pos: [3, 4, 5],
            face: FACE_UP,
            location: DVec3::new(3.5, 5.0, 5.5),
            inside: false,
        };
        assert_eq!(hit.neighbour(), [3, 5, 5]);
    }
}
