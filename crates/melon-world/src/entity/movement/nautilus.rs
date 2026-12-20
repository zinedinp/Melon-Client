//! `AbstractNautilus` (and the zombie one) under the local player: it swims
//! where the rider looks and dashes along that look on a released jump.

use glam::DVec3;

use super::camel::view_vector;
use super::happy_ghast::{look_input, turn_towards};
use super::horse;
use super::living::{self, Ride};
use super::mount::Mount;
use crate::entity::appearance::AppearanceFlag;

/// `executeRidersJump`'s and `onSyncedDataUpdated(DASH)`'s cooldown.
pub(crate) const DASH_COOLDOWN: i32 = 40;
/// `tickRidden`'s share of the turn a tick.
const TURN: f32 = 0.5;

/// `AbstractNautilus.onPlayerJump`: once the dash is ready.
pub(crate) fn on_player_jump(mount: &mut Mount, power: i32) {
    if mount.dash_cooldown <= 0 {
        mount.jump_pending = horse::pending_scale(power);
    }
}

/// One tick of a nautilus.
pub(crate) fn tick(ride: &mut Ride) {
    let old = ride.mob.body.pos;
    living::begin(ride.world, ride.mob, ride.traits);
    let (forward, up) = look_input(ride.rider);
    let input = DVec3::new(
        f64::from(ride.rider.strafe),
        f64::from(up),
        f64::from(forward),
    );
    turn_towards(ride, TURN);
    if ride.mount.jump_pending > 0.0 {
        dash(ride, ride.mount.jump_pending);
    }
    ride.mount.jump_pending = 0.0;
    let speed = ride.mob.attributes.speed;
    ride.mob.speed = if ride.mob.fluids.in_water() {
        0.0325 * speed
    } else {
        0.02 * speed
    };
    living::travel(ride.world, ride.mob, input, ride.traits);
    living::finish(ride.world, ride.mob, old);
    if ride.look.flags.on(AppearanceFlag::Dashing) && ride.mount.dash_cooldown < 35 {
        ride.look.flags.set(AppearanceFlag::Dashing, false);
    }
    if ride.mount.dash_cooldown > 0 {
        ride.mount.dash_cooldown -= 1;
    }
}

/// `executeRidersJump`: a push along the rider's look, stronger in water.
fn dash(ride: &mut Ride, amount: f32) {
    let look = view_vector(ride.rider.pitch, ride.rider.yaw);
    let push = if ride.mob.fluids.in_water() {
        1.2_f32
    } else {
        0.5
    };
    let scale = f64::from(push * amount)
        * f64::from(ride.mob.attributes.speed)
        * ride.mob.block_speed_factor(ride.world);
    ride.mob.body.velocity += look * scale;
    ride.mount.dash_cooldown = DASH_COOLDOWN;
    ride.look.flags.set(AppearanceFlag::Dashing, true);
}
