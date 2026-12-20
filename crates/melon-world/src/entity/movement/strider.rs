//! `Strider` under the local player with a warped fungus on a stick: it
//! walks ahead like a pig, stands on lava, and slows when out of the warm.

use glam::DVec3;
use miraculix::cast::Cast;
use pumpkin_data::tag::{self, Taggable};

use super::living::{self, Ride};
use super::pig;
use crate::block_motion;
use crate::entity::appearance::AppearanceFlag;
use crate::fluid::{self, FluidKind};
use crate::level::Level;
use crate::physics::{self, Aabb};

/// `Strider.getLiquidCollisionShape`'s height: half a block of lava holds it.
const LAVA_FLOOR: f64 = 0.5;
/// `Mob.DATA_MOB_FLAGS_ID`'s `NoAI` bit.
const MOB_NO_AI: u8 = 1;

/// A lava source in that cell: `LiquidBlock` at level 0.
fn lava_source(level: &Level, (x, y, z): (i32, i32, i32)) -> bool {
    fluid::fluid_of(physics::block_at(level, x, y, z))
        .is_some_and(|f| f.kind == FluidKind::Lava && f.amount == 8 && !f.falling)
}

/// `LiquidBlock.getCollisionShape` for a strider whose feet are at
/// `feet_y`: the top half of each lava source with no lava above, once it
/// is above that.
pub(crate) fn lava_floors(level: &Level, region: &Aabb, feet_y: f64) -> Vec<Aabb> {
    physics::cells(region, 0.0, 1)
        .filter(|&(x, y, z)| {
            feet_y > f64::from(y) + LAVA_FLOOR - f64::from(1.0e-5_f32)
                && lava_source(level, (x, y, z))
                && physics::fluid_at(level, x, y + 1, z) != Some(FluidKind::Lava)
        })
        .map(|(x, y, z)| {
            let min = DVec3::new(f64::from(x), f64::from(y), f64::from(z));
            Aabb {
                min,
                max: min + DVec3::new(1.0, LAVA_FLOOR, 1.0),
            }
        })
        .collect()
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

/// `Strider.tick`'s `setSuffocating` (without `NoAI`): cold out of warm
/// blocks and lava, by last tick's lava.
fn update_cold(ride: &mut Ride) {
    if ride.look.mob_flags & MOB_NO_AI != 0 {
        return;
    }
    let level = ride.world.level;
    let pos = ride.mob.body.pos;
    let warm =
        |block: &pumpkin_data::Block| block.has_tag(&tag::Block::MINECRAFT_STRIDER_WARM_BLOCKS);
    let inside = block_motion::block_at(level, pos);
    let on = block_motion::block_underfoot(level, pos, ride.mob.body.support.block);
    let in_warm = warm(inside) || warm(on) || ride.mob.fluids.lava > 0.0;
    ride.look.flags.set(AppearanceFlag::StriderCold, !in_warm);
}

/// One tick of a strider.
pub(crate) fn tick(ride: &mut Ride) {
    update_cold(ride);
    let old = ride.mob.body.pos;
    living::begin(ride.world, ride.mob, ride.traits);
    // `tickRidden`.
    ride.mob.body.yaw = ride.rider.yaw;
    ride.mob.pitch = ride.rider.pitch * 0.5;
    pig::tick_boost(ride);
    let cold = ride.look.flags.on(AppearanceFlag::StriderCold);
    let factor = f64::from(if cold { 0.35_f32 } else { 0.55_f32 });
    let boost = f64::from(ride.mount.steering.boost_factor(ride.look.boost_time));
    ride.mob.speed = (f64::from(ride.mob.attributes.speed) * factor * boost).nearest_as::<f32>();
    living::travel(ride.world, ride.mob, pig::AHEAD, ride.traits);
    living::finish(ride.world, ride.mob, old);
    float(ride);
}

/// `floatStrider`: on a lava surface it stands, in deeper lava it rises.
fn float(ride: &mut Ride) {
    if !ride.mob.fluids.in_lava() {
        return;
    }
    let level = ride.world.level;
    let (x, y, z) = cell_of(ride.mob.body.pos);
    let above_surface = ride.mob.body.pos.y > f64::from(y) + LAVA_FLOOR - f64::from(1.0e-5_f32);
    if above_surface && physics::fluid_at(level, x, y + 1, z) != Some(FluidKind::Lava) {
        let body = &mut ride.mob.body;
        body.on_ground = true;
        body.support = physics::update_support(
            level,
            &body.bounds(),
            body.pos,
            true,
            DVec3::ZERO,
            body.support,
        );
    } else {
        ride.mob.body.velocity = ride.mob.body.velocity * 0.5 + DVec3::new(0.0, 0.05, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::appearance::Appearance;
    use crate::entity::movement::Surroundings;
    use crate::entity::movement::living::tests::{ground, mob, world};
    use crate::entity::movement::living::{RiderInput, Trait, Traits};
    use crate::entity::movement::mount::Mount;

    #[test]
    fn a_strider_walks_over_a_lava_lake_and_is_warm_there() {
        let mut level = ground();
        let lava = pumpkin_data::Block::LAVA.default_state.id.as_u16();
        for x in 0..16 {
            for z in 0..16 {
                level.set_block([x, 63, z], lava, false);
            }
        }
        let base = world(&level);
        let mut strider = mob(DVec3::new(8.0, 63.5, 2.0), (0.9, 1.7), 0.175);
        let mut mount = Mount::default();
        let mut look = Appearance::default();
        let mut traits = Traits::plain();
        traits.flags.set(Trait::StandsOnLava, true);
        let rider = RiderInput::from_keys(0.0, 0.0, (0.0, 0.0));
        for _ in 0..20 {
            let region = strider.body.bounds().deflate(-3.0);
            let floors = lava_floors(&level, &region, strider.body.pos.y);
            let surroundings = Surroundings {
                colliders: &floors,
                ..base
            };
            tick(&mut Ride {
                world: &surroundings,
                mob: &mut strider,
                rider,
                mount: &mut mount,
                look: &mut look,
                traits,
            });
        }
        assert!(
            (strider.body.pos.y - 63.5).abs() < 1e-6,
            "{}",
            strider.body.pos.y
        );
        assert!(strider.body.pos.z > 4.0, "{}", strider.body.pos.z);
        assert!(!look.flags.on(AppearanceFlag::StriderCold));
    }
}
