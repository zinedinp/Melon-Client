//! `AbstractHorse` under the local player: its `getRiddenInput`,
//! `tickRidden` with the charged jump (`PlayerRideableJumping`), and the
//! rearing it starts on the client. A camel builds on it.

use glam::DVec3;
use melon_core::math::angle;
use miraculix::cast::Cast;

use super::living::{self, Ride, RiderInput};
use super::mount::Mount;
use crate::entity::appearance::Appearance;

/// `AbstractHorse.DATA_ID_FLAGS`' eating and standing bits.
const FLAG_EATING: u8 = 16;
const FLAG_STANDING: u8 = 32;
/// `Mob.DATA_MOB_FLAGS_ID`'s `NoAI` bit.
const MOB_NO_AI: u8 = 1;

/// `AbstractHorse.isStanding`.
pub(crate) fn standing(look: &Appearance) -> bool {
    look.horse_flags & FLAG_STANDING != 0
}

/// `PlayerRideableJumping.getPlayerJumpPendingScale`.
pub(crate) fn pending_scale(power: i32) -> f32 {
    if power >= 90 {
        1.0
    } else {
        0.4 + 0.4 * power.nearest_as::<f32>() / 90.0
    }
}

/// `AbstractHorse.onPlayerJump` (saddled, as it is steered); `rears` for
/// `canPerformRearing`.
pub(crate) fn on_player_jump(mount: &mut Mount, look: &mut Appearance, power: i32, rears: bool) {
    let power = if power < 0 {
        0
    } else {
        mount.allow_stand_sliding = true;
        // `standIfPossible`: `isEffectiveAi` holds for what the client moves, without `NoAI`.
        if rears && look.mob_flags & MOB_NO_AI == 0 {
            look.horse_flags = (look.horse_flags & !FLAG_EATING) | FLAG_STANDING;
            mount.stand_counter = 20;
        }
        power
    };
    mount.jump_pending = pending_scale(power);
}

/// `AbstractHorse.getRiddenInput`.
pub(crate) fn ridden_input(ride: &Ride) -> DVec3 {
    if ride.mob.body.on_ground
        && ride.mount.jump_pending == 0.0
        && standing(ride.look)
        && !ride.mount.allow_stand_sliding
    {
        return DVec3::ZERO;
    }
    let forward = if ride.rider.forward <= 0.0 {
        ride.rider.forward * 0.25
    } else {
        ride.rider.forward
    };
    DVec3::new(f64::from(ride.rider.strafe * 0.5), 0.0, f64::from(forward))
}

/// `AbstractHorse.tickRidden`: it faces where the rider looks (`rotation`,
/// `getRiddenRotation`), and a waiting jump goes off on the ground through `jump`.
pub(crate) fn tick_ridden(
    ride: &mut Ride,
    input: DVec3,
    (yaw, pitch): (f32, f32),
    jump: fn(&mut Ride, f32, DVec3),
) {
    ride.mob.body.yaw = yaw;
    ride.mob.pitch = pitch;
    if ride.mob.body.on_ground {
        if ride.mount.jump_pending > 0.0 {
            jump(ride, ride.mount.jump_pending, input);
        }
        ride.mount.jump_pending = 0.0;
    }
}

/// `AbstractHorse.executeRidersJump`.
fn execute_jump(ride: &mut Ride, amount: f32, input: DVec3) {
    let impulse = ride.mob.jump_power(ride.world, amount);
    ride.mob.body.velocity.y = f64::from(impulse);
    if input.z > 0.0 {
        let (sin, cos) = angle::sin_cos_deg(ride.mob.body.yaw);
        ride.mob.body.velocity += DVec3::new(
            f64::from(-0.4 * sin * amount),
            0.0,
            f64::from(0.4 * cos * amount),
        );
    }
}

/// The horse's look from its rider's (`getRiddenRotation`).
pub(crate) fn rider_rotation(rider: RiderInput) -> (f32, f32) {
    (rider.yaw, rider.pitch * 0.5)
}

/// `AbstractHorse.tick` after `LivingEntity.tick`: the rearing runs out,
/// and the slide it allowed with it.
pub(crate) fn after_tick(mount: &mut Mount, look: &mut Appearance) {
    if mount.stand_counter > 0 {
        mount.stand_counter -= 1;
        if mount.stand_counter <= 0 {
            look.horse_flags &= !FLAG_STANDING;
            mount.stand_counter = 0;
        }
    }
    if !standing(look) {
        mount.allow_stand_sliding = false;
    }
}

/// One tick of a horse, donkey, mule or undead horse.
pub(crate) fn tick(ride: &mut Ride) {
    let old = ride.mob.body.pos;
    living::begin(ride.world, ride.mob, ride.traits);
    let input = ridden_input(ride);
    tick_ridden(ride, input, rider_rotation(ride.rider), execute_jump);
    // `getRiddenSpeed`: its `MOVEMENT_SPEED`.
    ride.mob.speed = ride.mob.attributes.speed;
    living::travel(ride.world, ride.mob, input, ride.traits);
    living::finish(ride.world, ride.mob, old);
    after_tick(ride.mount, ride.look);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::movement::living::Traits;
    use crate::entity::movement::living::tests::{ground, mob, world};

    #[test]
    fn a_held_forward_walks_south_and_a_released_jump_lifts() {
        let level = ground();
        let world = world(&level);
        let mut horse = mob(DVec3::new(8.0, 64.0, 8.0), (1.396_484_4, 1.6), 0.225);
        let mut mount = Mount::default();
        let mut look = Appearance::default();
        let rider = RiderInput::from_keys(1.0, 0.0, (0.0, 0.0));
        let ride = |horse: &mut _, mount: &mut _, look: &mut _| {
            tick(&mut Ride {
                world: &world,
                mob: horse,
                rider,
                mount,
                look,
                traits: Traits::plain(),
            });
        };
        for _ in 0..10 {
            ride(&mut horse, &mut mount, &mut look);
        }
        assert!(horse.body.pos.z > 9.5, "{}", horse.body.pos.z);
        assert!((horse.body.pos.y - 64.0).abs() < 1e-6);
        on_player_jump(&mut mount, &mut look, 100, true);
        assert!(standing(&look));
        ride(&mut horse, &mut mount, &mut look);
        assert!(horse.body.velocity.y > 0.5, "{}", horse.body.velocity.y);
        assert_eq!(mount.jump_pending, 0.0);
    }

    #[test]
    fn a_rearing_horse_stands_still_unless_its_rider_made_it_rear() {
        let level = ground();
        let world = world(&level);
        let mut horse = mob(DVec3::new(8.0, 64.0, 8.0), (1.396_484_4, 1.6), 0.225);
        let mut mount = Mount::default();
        let mut look = Appearance {
            horse_flags: FLAG_STANDING,
            ..Appearance::default()
        };
        let rider = RiderInput::from_keys(1.0, 0.0, (0.0, 0.0));
        let ride = Ride {
            world: &world,
            mob: &mut horse,
            rider,
            mount: &mut mount,
            look: &mut look,
            traits: Traits::plain(),
        };
        assert_eq!(ridden_input(&ride), DVec3::ZERO);
        ride.mount.allow_stand_sliding = true;
        assert!(ridden_input(&ride).z > 0.9);
        let back = RiderInput::from_keys(-1.0, 0.0, (0.0, 0.0));
        let ride = Ride {
            rider: back,
            ..ride
        };
        assert!((ridden_input(&ride).z + 0.245).abs() < 1e-6);
    }
}
