//! Beds, as someone lies in them (vanilla `AbstractBedBlock`).

use glam::DVec3;
use pumpkin_data::tag::{self, Taggable};
use pumpkin_data::{Block, BlockStateId};

use crate::block_placement::{Dir, Edit};
use crate::level::Level;
use crate::pick;

/// `LivingEntity.setPosToBed`'s `adjustHeight`: lying above the mattress.
const ABOVE_MATTRESS: f64 = 0.125;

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
