//! `AvatarRenderer.setupRotations`'s glide and riptide turns, and the flight data
//! (`AvatarRenderer.extractFlightData`) they read.

use glam::{DVec3, Mat4, Vec3};
use melon_core::math::angle::{self, Rotation};
use miraculix::cast::Cast;

/// `Vec3.horizontalDistanceSqr` must pass this (`1.0E-5F`) for the glide to roll.
const MIN_HORIZONTAL_SQR: f32 = 1.0e-5;

/// `AvatarRenderState`'s `isFallFlying`, flight data and `isAutoSpinAttack`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flight {
    /// `isFallFlying`, with `fallFlyingTimeInTicks`.
    pub fall_flying: Option<f32>,
    /// `flyingYRot` in radians, when `shouldApplyFlyingYRot`.
    pub y_rot: Option<f32>,
    /// `isAutoSpinAttack`: a riptide spin.
    pub spin_attack: bool,
}

impl Flight {
    /// The avatar's glide after the body's yaw (`AvatarRenderer.setupRotations`), or `None`
    /// when not gliding.
    #[must_use]
    pub fn glide_turn(self, x_rot: f32) -> Option<Mat4> {
        let time = self.fall_flying?;
        let mut turn = Mat4::IDENTITY;
        if !self.spin_attack {
            turn *= Mat4::rot_x_deg(fall_flying_scale(time) * (-90.0 - x_rot));
        }
        if let Some(y_rot) = self.y_rot {
            turn *= Mat4::rot_y(y_rot);
        }
        Some(turn)
    }
}

/// `LivingEntityRenderer.setupRotations`'s riptide spin, head first along the look.
#[must_use]
pub fn spin_turn(x_rot: f32, age_in_ticks: f32) -> Mat4 {
    Mat4::rot_x_deg(-90.0 - x_rot) * Mat4::rot_y_deg(age_in_ticks * -75.0)
}

/// `AvatarRenderState.fallFlyingScale`: how far over a glide has tipped the body.
#[must_use]
pub fn fall_flying_scale(time: f32) -> f32 {
    (time * time / 100.0).clamp(0.0, 1.0)
}

/// `HumanoidMobRenderer.extractHumanoidRenderState`'s `speedValue`: a fast glide slows the
/// limbs' swing.
#[must_use]
pub fn speed_value(delta_movement: DVec3, fall_flying: bool) -> f32 {
    let speed = if fall_flying {
        let squared = delta_movement.length_squared().nearest_as::<f32>() / 0.2;
        squared * (squared * squared)
    } else {
        1.0
    };
    if speed < 1.0 { 1.0 } else { speed }
}

/// `AvatarRenderer.extractFlightData`'s `flyingYRot`: the signed angle between the
/// horizontal movement and the horizontal look, or `None` while either is too short.
#[must_use]
pub fn flying_y_rot(movement: DVec3, look: Vec3) -> Option<f32> {
    let look = look.as_dvec3();
    let min = f64::from(MIN_HORIZONTAL_SQR);
    let horizontal_sqr = |v: DVec3| v.x * v.x + v.z * v.z;
    if horizontal_sqr(movement) <= min || horizontal_sqr(look) <= min {
        return None;
    }
    let dot = normalized_horizontal(movement).dot(normalized_horizontal(look));
    let sign = movement.x * look.z - movement.z * look.x;
    Some((angle::signum(sign) * angle::acos(dot.abs().min(1.0))).nearest_as::<f32>())
}

/// `Vec3.horizontal().normalize()`.
fn normalized_horizontal(v: DVec3) -> DVec3 {
    let length = (v.x * v.x + v.z * v.z).sqrt();
    if length < f64::from(MIN_HORIZONTAL_SQR) {
        DVec3::ZERO
    } else {
        DVec3::new(v.x / length, 0.0, v.z / length)
    }
}

/// What an avatar keeps between ticks for its flight pose: `LivingEntity.fallFlyTicks`,
/// `ClientAvatarState.deltaMovementOnPreviousTick` and a remote player's
/// `lerpDeltaMovement`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlightClock {
    fall_fly_ticks: i32,
    prev_delta_movement: DVec3,
    /// `RemotePlayer.lerpDeltaMovement` and the steps left to it.
    motion_lerp: Option<(DVec3, u32)>,
}

impl FlightClock {
    /// `ClientAvatarState.tick`: the movement as the tick starts.
    pub fn start_tick(&mut self, delta_movement: DVec3) {
        self.prev_delta_movement = delta_movement;
    }

    /// `LivingEntity.tick`'s count of the glide's ticks.
    pub fn count_glide(&mut self, fall_flying: bool) {
        self.fall_fly_ticks = if fall_flying {
            self.fall_fly_ticks.wrapping_add(1)
        } else {
            0
        };
    }

    /// `RemotePlayer.lerpMotion`: the server's movement, reached over three ticks.
    pub fn lerp_motion(&mut self, target: DVec3) {
        self.motion_lerp = Some((target, 3));
    }

    /// `RemotePlayer.aiStep`'s step of `delta_movement` toward the server's.
    pub fn step_motion(&mut self, delta_movement: &mut DVec3) {
        let Some((target, steps)) = &mut self.motion_lerp else {
            return;
        };
        let n = f64::from(*steps);
        *delta_movement += DVec3::new(
            (target.x - delta_movement.x) / n,
            (target.y - delta_movement.y) / n,
            (target.z - delta_movement.z) / n,
        );
        *steps -= 1;
        if *steps == 0 {
            self.motion_lerp = None;
        }
    }

    /// `AvatarRenderer.extractFlightData` and `isAutoSpinAttack`; `look` is
    /// `getViewVector(partial)`.
    #[must_use]
    pub fn flight(
        &self,
        partial: f32,
        delta_movement: DVec3,
        look: Vec3,
        (fall_flying, spin_attack): (bool, bool),
    ) -> Flight {
        let t = f64::from(partial);
        let from = self.prev_delta_movement;
        let movement = DVec3::new(
            from.x + t * (delta_movement.x - from.x),
            from.y + t * (delta_movement.y - from.y),
            from.z + t * (delta_movement.z - from.z),
        );
        Flight {
            fall_flying: fall_flying.then(|| self.fall_fly_ticks.nearest_as::<f32>() + partial),
            y_rot: flying_y_rot(movement, look),
            spin_attack,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glide_tips_the_body_over_ten_ticks() {
        assert_eq!(fall_flying_scale(0.0), 0.0);
        assert_eq!(fall_flying_scale(5.0), 0.25);
        assert_eq!(fall_flying_scale(10.0), 1.0);
        assert_eq!(fall_flying_scale(30.0), 1.0);
        let mut clock = FlightClock::default();
        for _ in 0..4 {
            clock.count_glide(true);
        }
        let flight = clock.flight(0.5, DVec3::ZERO, Vec3::Z, (true, false));
        assert_eq!(flight.fall_flying, Some(4.5));
        clock.count_glide(false);
        assert_eq!(
            clock
                .flight(0.0, DVec3::ZERO, Vec3::Z, (true, false))
                .fall_flying,
            Some(0.0)
        );
    }

    #[test]
    fn a_glide_rolls_toward_the_side_it_drifts() {
        let look = Vec3::Z;
        assert_eq!(flying_y_rot(DVec3::new(0.0, -1.0, 0.0), look), None);
        assert_eq!(flying_y_rot(DVec3::new(0.0, 0.0, 1.0), look), Some(0.0));
        let right = flying_y_rot(DVec3::new(1.0, 0.0, 1.0), look).unwrap();
        assert!((right - angle::QUARTER_PI).abs() < 1e-6, "{right}");
        let left = flying_y_rot(DVec3::new(-1.0, 0.0, 1.0), look).unwrap();
        assert!((left + angle::QUARTER_PI).abs() < 1e-6, "{left}");
        // Gliding straight, the body lies along the look: its head ahead, its back up.
        let flight = Flight {
            fall_flying: Some(20.0),
            y_rot: Some(0.0),
            spin_attack: false,
        };
        let turn = flight.glide_turn(0.0).unwrap();
        let up = turn.transform_vector3(Vec3::Y);
        assert!(up.y.abs() < 1e-6 && up.z < -0.99, "{up}");
    }

    #[test]
    fn a_fast_glide_slows_the_limbs() {
        assert_eq!(speed_value(DVec3::new(0.3, 0.0, 0.0), true), 1.0);
        assert_eq!(speed_value(DVec3::new(2.0, 0.0, 0.0), false), 1.0);
        let fast = speed_value(DVec3::new(1.0, 0.0, 0.0), true);
        assert!((fast - 125.0).abs() < 1e-3, "{fast}");
    }
}
