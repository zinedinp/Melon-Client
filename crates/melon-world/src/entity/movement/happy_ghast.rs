//! `HappyGhast` under the local player in its harness: it flies where the
//! rider looks, up with the jump key, and turns after them slowly.

use glam::DVec3;
use melon_core::math::{angle, wrap_degrees};

use super::living::{self, Ride, RiderInput};

/// `HappyGhast.tickRidden`'s share of the turn a tick.
const TURN: f32 = 0.08;

/// The look's part of a swimmer's or flier's ridden input: ahead and up,
/// half as much backwards (`HappyGhast` / `AbstractNautilus.getRiddenInput`).
pub(crate) fn look_input(rider: RiderInput) -> (f32, f32) {
    if rider.forward == 0.0 {
        return (0.0, 0.0);
    }
    let pitch = rider.pitch * angle::DEG_TO_RAD;
    let (mut forward, mut up) = (angle::cos(pitch), -angle::sin(pitch));
    if rider.forward < 0.0 {
        forward *= -0.5;
        up *= -0.5;
    }
    (forward, up)
}

/// `tickRidden`'s easing towards the rider's yaw, by `share` of the gap.
pub(crate) fn turn_towards(ride: &mut Ride, share: f32) {
    let yaw = ride.mob.body.yaw;
    ride.mob.body.yaw = yaw + wrap_degrees(ride.rider.yaw - yaw) * share;
    ride.mob.pitch = ride.rider.pitch * 0.5;
}

/// One tick of a happy ghast.
pub(crate) fn tick(ride: &mut Ride) {
    let old = ride.mob.body.pos;
    living::begin(ride.world, ride.mob, ride.traits);
    let (forward, mut up) = look_input(ride.rider);
    if ride.rider.jumping {
        up += 0.5;
    }
    let flying_speed = ride.mob.attributes.flying_speed;
    let input = DVec3::new(
        f64::from(ride.rider.strafe),
        f64::from(up),
        f64::from(forward),
    ) * (f64::from(3.9_f32) * f64::from(flying_speed));
    turn_towards(ride, TURN);
    // `HappyGhast.travel`.
    let speed = flying_speed * 5.0 / 3.0;
    living::travel_flying(ride.world, ride.mob, input, (speed, speed));
    living::finish(ride.world, ride.mob, old);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::appearance::Appearance;
    use crate::entity::movement::living::tests::{ground, mob, world};
    use crate::entity::movement::living::{Trait, Traits};
    use crate::entity::movement::mount::Mount;

    #[test]
    fn a_happy_ghast_climbs_with_the_jump_key_and_eases_into_a_turn() {
        let level = ground();
        let world = world(&level);
        let mut ghast = mob(DVec3::new(8.0, 70.0, 8.0), (4.0, 4.0), 0.05);
        ghast.attributes.flying_speed = 0.05;
        ghast.body.on_ground = false;
        ghast.body.velocity = DVec3::ZERO;
        let mut mount = Mount::default();
        let mut look = Appearance::default();
        let mut rider = RiderInput::from_keys(0.0, 0.0, (90.0, 0.0));
        rider.jumping = true;
        let mut traits = Traits::plain();
        traits.flags.set(Trait::Climbs, false);
        let mut ride = Ride {
            world: &world,
            mob: &mut ghast,
            rider,
            mount: &mut mount,
            look: &mut look,
            traits,
        };
        tick(&mut ride);
        assert!(
            (ride.mob.body.yaw - 7.2).abs() < 1e-4,
            "{}",
            ride.mob.body.yaw
        );
        for _ in 0..10 {
            tick(&mut ride);
        }
        assert!(ride.mob.body.pos.y > 70.3, "{}", ride.mob.body.pos.y);
    }
}
