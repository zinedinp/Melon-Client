//! Beds, as someone lies in them (vanilla `AbstractBedBlock`).

use glam::DVec3;
use melon_core::math::angle::wrap_degrees;
use miraculix::cast::Cast;
use pumpkin_data::block_properties::Property;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockStateId};

use crate::block_placement::{Dir, Edit};
use crate::border::WorldBorder;
use crate::level::Level;
use crate::physics::{self, Aabb};
use crate::pick;

/// `LivingEntity.setPosToBed`'s `adjustHeight`: lying above the mattress.
const ABOVE_MATTRESS: f64 = 0.125;
/// `Avatar.STANDING_DIMENSIONS`, width and height.
const STANDING: (f64, f64) = (0.6, 1.8);

/// The bed at `pos`, if one is there.
fn bed_at(level: &Level, [x, y, z]: [i32; 3]) -> Option<Edit> {
    let id = BlockStateId::new(level.block_state(x, y, z)?)?;
    let block = Block::from_state_id(id);
    (block == &Block::STRAW_BED || block.has_tag(&tag::Block::MINECRAFT_BEDS))
        .then(|| Edit::of_state(id.as_u16()))
}

/// `AbstractBedBlock.getBedOrientation`: the way from the foot to the head.
#[must_use]
pub fn orientation(level: &Level, pos: [i32; 3]) -> Option<Dir> {
    bed_at(level, pos)?.facing()
}

/// `LivingEntity.setPosToBed`: the feet position of someone asleep in the bed whose head
/// is at `head`.
#[must_use]
pub fn lying_feet(level: &Level, head: [i32; 3]) -> Option<DVec3> {
    let bed = bed_at(level, head)?;
    // `StrawBedBlock.getSleepHeight`: its foot's height, without the pillow.
    let mattress = if bed.block == &Block::STRAW_BED {
        let foot = bed.facing()?.opposite().offset(head);
        bed_at(level, foot).filter(|foot| foot.block == bed.block)?;
        foot
    } else {
        head
    };
    let top = pick::outline_shapes(level, mattress.into())
        .map(|shape| shape.max.y)
        .reduce(f64::max)?;
    Some(DVec3::new(
        f64::from(head[0]) + 0.5,
        top + ABOVE_MATTRESS,
        f64::from(head[2]) + 0.5,
    ))
}

/// `LivingEntity.stopSleeping` of a player facing `yaw`, in the bed whose head is at
/// `head`: the feet position and the yaw it gets up with.
#[must_use]
pub fn get_up(
    level: &Level,
    border: &WorldBorder,
    head: [i32; 3],
    yaw: f32,
) -> Option<(DVec3, f32)> {
    let forward = orientation(level, head)?;
    let bed = bottom_center(head);
    let feet = stand_up_position(level, border, head, forward, yaw)
        .unwrap_or_else(|| bed + DVec3::new(0.0, 1.1, 0.0));
    let look = bed - feet;
    let yaw = look.z.atan2(look.x).to_degrees() - 90.0;
    Some((feet, wrap_degrees(yaw.nearest_as::<f32>())))
}

/// `Vec3.atBottomCenterOf`.
fn bottom_center([x, y, z]: [i32; 3]) -> DVec3 {
    DVec3::new(f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5)
}

/// `AbstractBedBlock.findStandUpPosition`.
fn stand_up_position(
    level: &Level,
    border: &WorldBorder,
    head: [i32; 3],
    forward: Dir,
    yaw: f32,
) -> Option<DVec3> {
    let right = forward.clockwise();
    let (sin, cos) = yaw.to_radians().sin_cos();
    let [dx, _, dz] = right.step().map(f64::from);
    let side = if dx * -f64::from(sin) + dz * f64::from(cos) > 0.0 {
        right.opposite()
    } else {
        right
    };
    // Steps to the side and forward.
    let around = [
        (1, 0),
        (1, -1),
        (1, -2),
        (0, -2),
        (-1, -2),
        (-1, -1),
        (-1, 0),
        (-1, 1),
        (0, 1),
        (1, 1),
    ];
    let above = [(0, 0), (0, -1)];
    let below = Dir::Down.offset(head);
    let find = |[x, y, z]: [i32; 3], offsets: &[(i32, i32)], avoid_danger: bool| {
        let ([side_x, _, side_z], [forward_x, _, forward_z]) = (side.step(), forward.step());
        offsets.iter().find_map(|&(s, f)| {
            let pos = [
                x + side_x * s + forward_x * f,
                y,
                z + side_z * s + forward_z * f,
            ];
            dismount_location(level, border, pos, avoid_danger)
        })
    };
    let bunk_bed = bed_at(level, below).is_some();
    [true, false].into_iter().find_map(|avoid_danger| {
        find(head, &around, avoid_danger)
            .or_else(|| {
                bunk_bed
                    .then(|| find(below, &around, avoid_danger))
                    .flatten()
            })
            .or_else(|| find(head, &above, avoid_danger))
    })
}

/// `DismountHelper.findSafeDismountLocation` for a player.
fn dismount_location(
    level: &Level,
    border: &WorldBorder,
    pos: [i32; 3],
    avoid_danger: bool,
) -> Option<DVec3> {
    let below = Dir::Down.offset(pos);
    if avoid_danger && is_dangerous(&state_at(level, pos)) {
        return None;
    }
    let floor = floor_top(level, pos)
        .or_else(|| {
            floor_top(level, below)
                .filter(|top| *top >= 1.0)
                .map(|top| top - 1.0)
        })
        .filter(|floor| *floor < 1.0)?;
    if avoid_danger && floor <= 0.0 && is_dangerous(&state_at(level, below)) {
        return None;
    }
    let feet = bottom_center(pos) + DVec3::new(0.0, floor, 0.0);
    let body = Aabb::at_feet(feet, STANDING.0, STANDING.1);
    let suffocates = [pos, Dir::Up.offset(pos)].into_iter().any(|pos| {
        state_at(level, pos)
            .block
            .has_tag(&tag::Block::MINECRAFT_INVALID_SPAWN_INSIDE)
    });
    let free = !suffocates
        && physics::block_boxes(level, &body).is_empty()
        && border.contains(body.min.x, body.min.z)
        && border.contains(body.max.x - 1.0e-5, body.max.z - 1.0e-5);
    free.then_some(feet)
}

fn state_at(level: &Level, [x, y, z]: [i32; 3]) -> Edit {
    Edit::of_state(physics::block_at(level, x, y, z))
}

/// The top of `DismountHelper.nonClimbableShape`, above the bottom of its block.
fn floor_top(level: &Level, pos: [i32; 3]) -> Option<f64> {
    let state = state_at(level, pos);
    let open_trapdoor = state.block.has_tag(&tag::Block::MINECRAFT_TRAPDOORS)
        && state.has(|prop| prop == Property::Open(true));
    if open_trapdoor || state.block.has_tag(&tag::Block::MINECRAFT_CLIMBABLE) {
        return None;
    }
    physics::block_shapes(level, pos.into())
        .map(|shape| shape.max.y - f64::from(pos[1]))
        .reduce(f64::max)
}

/// `EntityType.isBlockDangerous` for a player.
fn is_dangerous(state: &Edit) -> bool {
    let block = state.block;
    [
        &Block::LAVA,
        &Block::MAGMA_BLOCK,
        &Block::LAVA_CAULDRON,
        &Block::WITHER_ROSE,
        &Block::SWEET_BERRY_BUSH,
        &Block::CACTUS,
        &Block::POWDER_SNOW,
    ]
    .contains(&block)
        || block.has_tag(&tag::Block::MINECRAFT_FIRE)
        || (block.has_tag(&tag::Block::MINECRAFT_CAMPFIRES)
            && state.has(|prop| prop == Property::Lit(true)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};

    #[test]
    fn a_sleeper_gets_up_on_the_first_free_and_safe_side() {
        let mut level = Level::default();
        for (cx, cz) in [(-1, -1), (-1, 0), (0, -1), (0, 0)] {
            let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
            for section in &mut sections[..8] {
                *section = Section::filled(1);
            }
            level.insert(Chunk::new(cx, cz, sections));
        }
        let head = [0, 64, 0];
        let mut bed = Edit::default_of(&Block::RED_BED);
        bed.set_facing(Dir::North);
        level.set_block([0, 64, 1], bed.state(), false);
        level.set_block(head, bed.state(), false);
        let border = WorldBorder::default();
        let up = |level: &Level| get_up(level, &border, head, 0.0).expect("bed");

        assert_eq!(up(&level), (DVec3::new(1.5, 64.0, 0.5), 90.0));

        level.set_block([1, 64, 0], 1, false);
        level.set_block(
            [1, 63, 1],
            Block::MAGMA_BLOCK.default_state.id.as_u16(),
            false,
        );
        assert_eq!(up(&level).0, DVec3::new(1.5, 64.0, 2.5));
    }
}
