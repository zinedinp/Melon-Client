//! `Camel` (and its husk) under the local player: a horse that sits,
//! dashes instead of jumping, and runs faster while its rider sprints.

use glam::DVec3;
use melon_core::math::angle;

use super::horse;
use super::living::{self, Ride};
use super::mount::Mount;
use crate::entity::appearance::{Appearance, AppearanceFlag};

/// `Camel.executeRidersJump`'s and `onSyncedDataUpdated(DASH)`'s cooldown.
pub(crate) const DASH_COOLDOWN: i32 = 55;
/// `Pose.STANDING`'s id.
const POSE_STANDING: i32 = 0;

/// `isCamelSitting`.
fn sitting(look: &Appearance) -> bool {
    look.camel_pose_tick < 0
}

/// `isInPoseTransition`, by `getPoseTime`.
fn in_transition(look: &Appearance, game_time: i64) -> bool {
    let pose_time = game_time.saturating_sub(look.camel_pose_tick.saturating_abs());
    pose_time < if sitting(look) { 40 } else { 52 }
}

/// `refuseToMove`: sitting, or getting up or down.
pub(crate) fn refuses_to_move(look: &Appearance, game_time: i64) -> bool {
    sitting(look) || in_transition(look, game_time)
}

/// `Camel.onPlayerJump`: only on the ground and once the dash is ready.
pub(crate) fn on_player_jump(
    mount: &mut Mount,
    look: &mut Appearance,
    power: i32,
    on_ground: bool,
) {
    if mount.dash_cooldown <= 0 && on_ground {
        horse::on_player_jump(mount, look, power, false);
    }
}

/// `Entity.calculateViewVector`.
pub(crate) fn view_vector(pitch: f32, yaw: f32) -> DVec3 {
    let x_rad = pitch * angle::DEG_TO_RAD;
    let y_rad = -yaw * angle::DEG_TO_RAD;
    let (y_sin, y_cos) = (angle::sin(y_rad), angle::cos(y_rad));
    let (x_sin, x_cos) = (angle::sin(x_rad), angle::cos(x_rad));
    DVec3::new(
        f64::from(y_sin * x_cos),
        f64::from(-x_sin),
        f64::from(y_cos * x_cos),
    )
}

/// `Vec3.normalize`: nothing for a vector too short.
fn normalize(v: DVec3) -> DVec3 {
    let length = v.length();
    if length < 1.0e-5 {
        DVec3::ZERO
    } else {
        v / length
    }
}

/// `Camel.executeRidersJump`: the dash along its look.
fn execute_jump(ride: &mut Ride, amount: f32, _input: DVec3) {
    let momentum = f64::from(ride.mob.jump_power(ride.world, 1.0));
    let look = view_vector(ride.mob.pitch, ride.mob.body.yaw);
    let flat = normalize(DVec3::new(look.x, 0.0, look.z));
    let reach = f64::from(22.2222_f32 * amount)
        * f64::from(ride.mob.attributes.speed)
        * ride.mob.block_speed_factor(ride.world);
    let lift = f64::from(1.4285_f32 * amount) * momentum;
    ride.mob.body.velocity += flat * reach + DVec3::new(0.0, lift, 0.0);
    ride.mount.dash_cooldown = DASH_COOLDOWN;
    ride.look.flags.set(AppearanceFlag::Dashing, true);
}

/// One tick of a camel.
pub(crate) fn tick(ride: &mut Ride) {
    let old = ride.mob.body.pos;
    let game_time = ride.world.game_time;
    living::begin(ride.world, ride.mob, ride.traits);
    let refuses = refuses_to_move(ride.look, game_time);
    let input = if refuses {
        DVec3::ZERO
    } else {
        horse::ridden_input(ride)
    };
    let rotation = if refuses {
        (ride.mob.body.yaw, ride.mob.pitch)
    } else {
        horse::rider_rotation(ride.rider)
    };
    horse::tick_ridden(ride, input, rotation, execute_jump);
    // `standUp` when the rider pushes forward.
    if ride.rider.forward > 0.0 && sitting(ride.look) && !in_transition(ride.look, game_time) {
        ride.look.pose = POSE_STANDING;
        ride.look.camel_pose_tick = game_time;
    }
    let bonus = if ride.rider.sprinting && ride.mount.dash_cooldown == 0 {
        0.1
    } else {
        0.0
    };
    ride.mob.speed = ride.mob.attributes.speed + bonus;
    let mut input = input;
    if refuses_to_move(ride.look, game_time) && ride.mob.body.on_ground {
        ride.mob.body.velocity.x = 0.0;
        ride.mob.body.velocity.z = 0.0;
        input = DVec3::new(0.0, input.y, 0.0);
    }
    living::travel(ride.world, ride.mob, input, ride.traits);
    living::finish(ride.world, ride.mob, old);
    horse::after_tick(ride.mount, ride.look);
    after_tick(ride);
}

/// `Camel.tick` after the horse's: the dash ends on landing, its cooldown
/// runs, and a camel sitting in water stands at once.
fn after_tick(ride: &mut Ride) {
    let dashing = ride.look.flags.on(AppearanceFlag::Dashing);
    if dashing
        && ride.mount.dash_cooldown < 50
        && (ride.mob.body.on_ground || ride.mob.fluids.in_liquid())
    {
        ride.look.flags.set(AppearanceFlag::Dashing, false);
    }
    if ride.mount.dash_cooldown > 0 {
        ride.mount.dash_cooldown -= 1;
    }
    if sitting(ride.look) && ride.mob.fluids.in_water() {
        ride.look.pose = POSE_STANDING;
        ride.look.camel_pose_tick = (ride.world.game_time - 52 - 1).max(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::movement::living::tests::{ground, mob, world};
    use crate::entity::movement::living::{RiderInput, Traits};

    #[test]
    fn a_sitting_camel_stays_put_and_a_dash_is_ready_again_after_its_cooldown() {
        let level = ground();
        let mut surroundings = world(&level);
        surroundings.game_time = 1000;
        let mut camel = mob(DVec3::new(8.0, 64.0, 8.0), (1.7, 2.375), 0.09);
        let mut mount = Mount::default();
        let mut look = Appearance {
            camel_pose_tick: -10,
            ..Appearance::default()
        };
        let rider = RiderInput::from_keys(1.0, 0.0, (0.0, 0.0));
        let mut ride = Ride {
            world: &surroundings,
            mob: &mut camel,
            rider,
            mount: &mut mount,
            look: &mut look,
            traits: Traits::plain(),
        };
        tick(&mut ride);
        assert!((ride.mob.body.pos.z - 8.0).abs() < 1e-9);
        assert_eq!(ride.look.camel_pose_tick, 1000, "it stands up");
        assert!(refuses_to_move(ride.look, 1000));
        on_player_jump(ride.mount, ride.look, 100, true);
        assert!(ride.mount.jump_pending > 0.0);
        ride.look.camel_pose_tick = 0;
        tick(&mut ride);
        assert!(
            ride.mob.body.velocity.z > 0.5,
            "{}",
            ride.mob.body.velocity.z
        );
        assert_eq!(ride.mount.dash_cooldown, DASH_COOLDOWN - 1);
        on_player_jump(ride.mount, ride.look, 100, true);
        assert_eq!(ride.mount.jump_pending, 0.0, "not while it cools down");
    }
}
