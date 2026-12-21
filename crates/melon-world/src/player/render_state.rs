//! What the drawn player and the camera see between ticks.

use super::PlayerState;
use super::first_person;
use super::hands::ItemUse;
use super::movement::Pose;
use crate::entity::avatar_rotations;
use crate::entity::humanoid::HumanoidFlag;
use crate::entity::humanoid::{ArmPose, HumanoidRenderState, SwingPose};
use crate::entity::living::{Swim, SwimTurn};
use crate::entity::player::{Arm, AvatarRenderState, ShownParts};
use crate::player::PlayerFlag;
use glam::{DVec3, Mat4, Vec3};
use melon_core::bits::Bits;
use melon_core::math::angle::{self, PI, Rotation};
use melon_core::math::euler::{self, Look};
use melon_core::math::wrap_degrees;
use miraculix::cast::Cast;
use pumpkin_data::data_component_impl::SwingAnimationType;

impl PlayerState {
    /// Once a frame.
    pub fn update_render(&mut self, partial: f32, dt: f32) {
        let dt = dt.min(0.1);
        self.partial = partial.clamp(0.0, 1.0);
        self.pos = self.prev_feet.lerp(self.feet, f64::from(self.partial));

        self.age_ticks += 20.0 * dt;

        let remaining = 0.5f32.powf(20.0 * dt);
        self.yaw_bob = self.yaw() + wrap_degrees(self.yaw_bob - self.yaw()) * remaining;
        self.pitch_bob = self.pitch_degrees + (self.pitch_bob - self.pitch_degrees) * remaining;
    }

    /// `Player.getRopeHoldPosition`.
    #[must_use]
    pub fn rope_hold(&self, main_arm: Arm) -> Vec3 {
        let height = self.box_height().nearest_as::<f32>();
        crate::entity::leash::player_hold(
            self.pos.as_vec3(),
            self.y_rot,
            main_arm == Arm::Right,
            self.flags.on(PlayerFlag::Crouching),
            height,
        )
    }

    /// Where the fishing line leaves the hand in a view that isn't first person.
    #[must_use]
    pub fn rod_hand(&self, right: bool) -> Vec3 {
        crate::entity::fishing::hand_third_person(
            self.eye().as_vec3(),
            self.y_rot,
            right,
            self.flags.on(PlayerFlag::Crouching),
            1.0,
        )
    }

    /// Camera position.
    #[must_use]
    pub fn eye(&self) -> DVec3 {
        self.pos + DVec3::new(0.0, f64::from(self.eye_height()), 0.0)
    }

    /// `Camera.setup`'s position.
    #[must_use]
    pub fn camera_eye(&self) -> DVec3 {
        let height = self.camera_eye_old + (self.camera_eye - self.camera_eye_old) * self.partial;
        self.pos + DVec3::new(0.0, f64::from(height), 0.0)
    }

    /// `Entity.getViewVector`: where it looks, as gameplay reads it.
    #[must_use]
    pub fn forward_vector(&self) -> Vec3 {
        self.look_angles().view_vector()
    }

    /// The item being used, whose `UseEffects` slow the next ticks.
    pub fn set_item_use(&mut self, item_use: Option<ItemUse>) {
        self.item_use = item_use;
    }

    /// `GameRenderer.bobView`.
    #[must_use]
    pub fn view_bob(&self) -> Mat4 {
        let partial = self.partial;
        let step = self.walk_dist - self.walk_dist_old;
        let walked = -(self.walk_dist + step * partial);
        let bob = self.bob_old + (self.bob - self.bob_old) * partial;
        view_bob(walked, bob)
    }

    /// What the body is drawn as this frame.
    #[must_use]
    pub fn avatar_state(
        &self,
        arms: ArmPoses,
        swing: Option<SwingPose>,
        spectator: bool,
        shown: ShownParts,
    ) -> AvatarRenderState {
        // `LivingEntityRenderer.extractRenderState`'s body for a passenger.
        let yaw = self.view_angles().y_rot - 180.0;
        let (body_yaw, head_turn) =
            match self.ride_body.filter(|_| self.flags.on(PlayerFlag::Riding)) {
                Some(super::RideBody::Living(before, now)) => {
                    let mount = crate::entity::living::rot_lerp(self.partial, before, now);
                    let turn = melon_core::math::wrap_degrees(yaw - mount).clamp(-85.0, 85.0);
                    let body = yaw - turn + if turn.abs() > 50.0 { turn * 0.2 } else { 0.0 };
                    (body, yaw - body)
                }
                Some(super::RideBody::Set(before, now)) => {
                    let body = crate::entity::living::rot_lerp(self.partial, before, now);
                    (body, yaw - body)
                }
                None => (self.yaw(), 0.0),
            };
        let gliding = self.flags.on(PlayerFlag::Gliding);
        let swim_amount =
            self.swim_amount_old + (self.swim_amount - self.swim_amount_old) * self.partial;
        AvatarRenderState {
            humanoid: HumanoidRenderState {
                x_rot: self.pitch_degrees,
                y_rot: melon_core::math::wrap_degrees(head_turn),
                flags: Bits::NONE
                    .with(HumanoidFlag::Riding, self.flags.on(PlayerFlag::Riding))
                    .with(HumanoidFlag::Crouching, self.pose == Pose::Crouching)
                    .with(HumanoidFlag::UsingItem, self.item_use.is_some())
                    .with(HumanoidFlag::FallFlying, gliding),
                walk_position: self.walk.position(self.partial),
                walk_speed: self.walk.speed(self.partial),
                speed_value: avatar_rotations::speed_value(self.velocity, gliding),
                age_in_ticks: self.age_ticks,
                swim_amount,
                right_arm_pose: arms.right,
                left_arm_pose: arms.left,
                swing,
                ..Default::default()
            },
            position: self.pos.as_vec3(),
            body_yaw,
            spectator,
            shown,
            death_time: 0.0,
            lying: None,
            upside_down: None,
            scale: self.scale().nearest_as::<f32>(),
            swim: Swim {
                amount: swim_amount,
                turn: SwimTurn::Avatar {
                    in_water: self.flags.on(PlayerFlag::InWater),
                    visually_swimming: self.lying_flat(),
                },
            },
            flight: self.flight_clock.flight(
                self.partial,
                self.velocity,
                self.forward_vector(),
                (gliding, self.spin_ticks > 0),
            ),
        }
    }

    /// `ClientAvatarState.getInterpolatedBob` and `getInterpolatedWalkDistance`, for the cape.
    #[must_use]
    pub fn cape_bob_and_walk(&self) -> (f32, f32) {
        let partial = self.partial;
        (
            self.bob_old + (self.bob - self.bob_old) * partial,
            self.walk_dist_old + (self.walk_dist - self.walk_dist_old) * partial,
        )
    }

    /// World matrix for the bare first-person arm, lowered by `lowered`
    #[must_use]
    pub fn first_person_arm_transform(
        &self,
        eye: Vec3,
        arm: Arm,
        lowered: f32,
        (attack, swing): (f32, Option<SwingAnimationType>),
    ) -> Mat4 {
        self.hand_space(eye) * first_person::player_arm(arm, lowered, attack, swing)
    }

    /// Where first-person hands are drawn from.
    #[must_use]
    pub fn hand_space(&self, eye: Vec3) -> Mat4 {
        // The camera's own rotation, so the hand doesn't drift off it.
        let rotation = euler::rotation_matrix(self.view_angles().camera_rotation());
        let cam_to_world = Mat4::from_translation(eye) * Mat4::from_mat3(rotation);
        let yaw_lag = wrap_degrees(self.yaw() - self.yaw_bob);
        let pitch_lag = self.pitch_degrees - self.pitch_bob;
        let sway = Mat4::rot_x_deg(pitch_lag * 0.1) * Mat4::rot_y_deg(yaw_lag * 0.1);
        cam_to_world * sway
    }
}

/// How each arm holds its item (`AvatarRenderer.getArmPose`).
#[derive(Clone, Copy, Default, Debug)]
pub struct ArmPoses {
    pub right: ArmPose,
    pub left: ArmPose,
}

impl ArmPoses {
    /// The main hand is `main_arm`, the offhand the other.
    #[must_use]
    pub fn new(main_arm: Arm, main_hand: ArmPose, offhand: ArmPose) -> Self {
        let offhand = offhand.offhand_of(main_hand);
        match main_arm {
            Arm::Right => Self {
                right: main_hand,
                left: offhand,
            },
            Arm::Left => Self {
                right: offhand,
                left: main_hand,
            },
        }
    }
}

/// `GameRenderer.bobView` of a player camera entity that walked `walked` (backwards
/// interpolated) with the interpolated `bob`.
#[must_use]
pub fn view_bob(walked: f32, bob: f32) -> Mat4 {
    let (sin, cos) = angle::sin_cos(walked * PI);
    Mat4::from_translation(Vec3::new(sin * bob * 0.5, -(cos * bob).abs(), 0.0))
        * Mat4::rot_z_deg(sin * bob * 3.0)
        * Mat4::rot_x_deg((angle::cos(walked * PI - 0.2) * bob).abs() * 5.0)
}

/// `Entity.calculateViewVector` for Melon's `yaw` (0 looks north) and
/// `pitch`.
#[must_use]
pub fn forward_vector_for(yaw_degrees: f32, pitch_degrees: f32) -> Vec3 {
    Look::from_melon(yaw_degrees, pitch_degrees).view_vector()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Melon's yaw 0 looks north, and the camera turns as the old
    /// `rot_x(pitch) * rot_y(yaw)` view did.
    #[test]
    fn melons_yaw_is_vanillas_turned_half_way() {
        for (yaw, pitch) in [(0.0, 0.0), (37.0, -20.0), (-140.0, 85.0), (275.0, 10.0)] {
            let look = Look::from_melon(yaw, pitch);
            let expected = Mat4::rot_x_deg(pitch) * Mat4::rot_y_deg(yaw);
            let view = euler::Orientation::new(look).view;
            // `rot_*` turn by the table: a step (1e-4) off the exact view.
            assert!(view.abs_diff_eq(expected, 1e-4), "{yaw} {pitch}");
            let ahead = view.transform_vector3(forward_vector_for(yaw, pitch));
            assert!(ahead.abs_diff_eq(Vec3::NEG_Z, 1e-4), "{ahead}");
        }
        assert!(forward_vector_for(0.0, 0.0).abs_diff_eq(Vec3::NEG_Z, 1e-6));
    }
}
