//! `Pig` under the local player with a carrot on a stick: it always walks
//! ahead, where the rider looks, faster while boosted.

use glam::DVec3;
use miraculix::cast::Cast;

use super::living::{self, Ride};

/// `Pig.getRiddenSpeed`'s factor on `MOVEMENT_SPEED`.
const RIDDEN_SPEED: f64 = 0.225;

/// `Pig.getRiddenInput`: straight ahead.
pub(crate) const AHEAD: DVec3 = DVec3::new(0.0, 0.0, 1.0);

/// `ItemBasedSteering.tickBoost` with the synced boost length.
pub(crate) fn tick_boost(ride: &mut Ride) {
    ride.mount.steering.tick_boost(&mut ride.look.boost_time);
}

/// One tick of a pig.
pub(crate) fn tick(ride: &mut Ride) {
    let old = ride.mob.body.pos;
    living::begin(ride.world, ride.mob, ride.traits);
    // `tickRidden`.
    ride.mob.body.yaw = ride.rider.yaw;
    ride.mob.pitch = ride.rider.pitch * 0.5;
    tick_boost(ride);
    let boost = ride.mount.steering.boost_factor(ride.look.boost_time);
    let speed = f64::from(ride.mob.attributes.speed) * RIDDEN_SPEED * f64::from(boost);
    ride.mob.speed = speed.nearest_as::<f32>();
    living::travel(ride.world, ride.mob, AHEAD, ride.traits);
    living::finish(ride.world, ride.mob, old);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::appearance::Appearance;
    use crate::entity::movement::living::tests::{ground, mob, world};
    use crate::entity::movement::living::{RiderInput, Traits};
    use crate::entity::movement::mount::Mount;

    #[test]
    fn a_pig_walks_where_its_rider_looks_and_a_boost_speeds_it_up() {
        let level = ground();
        let world = world(&level);
        let run = |boost: i32| {
            let mut pig = mob(DVec3::new(8.0, 64.0, 8.0), (0.9, 0.9), 0.25);
            let mut mount = Mount::default();
            let mut look = Appearance {
                boost_time: boost,
                ..Appearance::default()
            };
            mount.steering.on_synced(boost);
            let rider = RiderInput::from_keys(0.0, 0.0, (-90.0, 0.0));
            for _ in 0..20 {
                tick(&mut Ride {
                    world: &world,
                    mob: &mut pig,
                    rider,
                    mount: &mut mount,
                    look: &mut look,
                    traits: Traits::plain(),
                });
            }
            pig.body.pos.x - 8.0
        };
        let plain = run(0);
        assert!(plain > 0.5, "east at yaw -90: {plain}");
        assert!(run(40) > plain * 1.4);
    }
}
