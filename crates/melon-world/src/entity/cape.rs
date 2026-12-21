//! A player's cape (`CapeLayer`, `PlayerCapeModel`) and what moves it and the wings
//! (`ClientAvatarState`, `LivingEntity.elytraAnimationState`).

use glam::{DVec3, Quat, Vec3};

use crate::entity::avatar_rotations::fall_flying_scale;
use crate::entity::mobs::projectile::rotate_by;
use crate::entity::model::{LayerDefinition, Model, ModelPose, PartDefinition, PartId};
use crate::entity::wings::ElytraAnimationState;
use crate::model_part::{Cube, Pose};
use melon_core::math::angle::{self, DEG_TO_RAD, PI};
use miraculix::cast::Cast;

/// `CapeLayer.submit`'s shift for a cape over a chestplate, in blocks.
pub const OVER_ARMOR: Vec3 = Vec3::new(0.0, -0.053_125, 0.068_75);

/// `ClientAvatarState.moveCloak`'s distance past which the cloak jumps along.
const TELEPORT_THRESHOLD: f64 = 10.0;

/// `ClientAvatarState`'s cloak and bob: where the cape trails from.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CloakState {
    cloak: DVec3,
    cloak_old: DVec3,
    bob: f32,
    bob_old: f32,
}

impl CloakState {
    /// `ClientAvatarState.moveCloak`: a quarter of the way to `position`.
    pub fn tick(&mut self, position: DVec3) {
        self.cloak_old = self.cloak;
        for axis in 0..3 {
            let gap = position[axis] - self.cloak[axis];
            if (-TELEPORT_THRESHOLD..=TELEPORT_THRESHOLD).contains(&gap) {
                self.cloak[axis] += gap * 0.25;
            } else {
                self.cloak[axis] = position[axis];
                self.cloak_old[axis] = self.cloak[axis];
            }
        }
    }

    /// `ClientAvatarState.updateBob`.
    pub fn update_bob(&mut self, target: f32) {
        self.bob_old = self.bob;
        self.bob += (target - self.bob) * 0.4;
    }

    /// `ClientAvatarState.resetBob`.
    pub fn reset_bob(&mut self) {
        self.bob_old = self.bob;
        self.bob = 0.0;
    }

    /// `getInterpolatedCloakX/Y/Z`.
    #[must_use]
    pub fn cloak(&self, partial: f32) -> DVec3 {
        self.cloak_old.lerp(self.cloak, f64::from(partial))
    }

    /// `getInterpolatedBob`.
    #[must_use]
    pub fn bob(&self, partial: f32) -> f32 {
        self.bob_old + (self.bob - self.bob_old) * partial
    }
}

/// `AbstractClientPlayer.updateBob`'s target.
#[must_use]
pub fn bob_target(on_ground: bool, dying: bool, swimming: bool, delta_movement: DVec3) -> f32 {
    if on_ground && !dying && !swimming {
        delta_movement
            .truncate()
            .length()
            .nearest_as::<f32>()
            .min(0.1)
    } else {
        0.0
    }
}

/// `AvatarRenderState.capeFlap`, `capeLean` and `capeLean2`, degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CapeState {
    pub flap: f32,
    pub lean: f32,
    pub lean2: f32,
}

/// What `AvatarRenderer.extractCapeState` reads besides the cloak.
#[derive(Clone, Copy, Debug)]
pub struct CapeInput {
    /// The interpolated position.
    pub position: DVec3,
    /// `yBodyRot` in Melon's convention (0 faces north), interpolated, degrees.
    pub body_yaw: f32,
    /// `fallFlyingTimeInTicks`.
    pub fall_flying_time: f32,
    /// `getInterpolatedBob`.
    pub bob: f32,
    /// `getInterpolatedWalkDistance`.
    pub walk_distance: f32,
}

impl CapeState {
    /// `AvatarRenderer.extractCapeState`.
    #[must_use]
    pub fn extract(cloak: DVec3, input: CapeInput) -> Self {
        let delta = cloak - input.position;
        let body_rot = (input.body_yaw + 180.0) * DEG_TO_RAD;
        let forward_x = f64::from(angle::sin(body_rot));
        let forward_z = f64::from(-angle::cos(body_rot));
        let flap = (delta.y.nearest_as::<f32>() * 10.0).clamp(-6.0, 32.0);
        let lean = (delta.x * forward_x + delta.z * forward_z).nearest_as::<f32>() * 100.0;
        let lean = (lean * (1.0 - fall_flying_scale(input.fall_flying_time))).clamp(0.0, 150.0);
        let lean2 = ((delta.x * forward_z - delta.z * forward_x).nearest_as::<f32>() * 100.0)
            .clamp(-20.0, 20.0);
        let flap = flap + angle::sin(input.walk_distance * 6.0) * 32.0 * input.bob;
        Self { flap, lean, lean2 }
    }
}

/// What turns an avatar's wings and cape: its `elytraAnimationState` and `ClientAvatarState`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AvatarBack {
    pub elytra: ElytraAnimationState,
    pub cloak: CloakState,
}

/// The wings' angles and the cape's swing for a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BackPose {
    /// `elytraRotX/Y/Z`.
    pub elytra_rot: Vec3,
    pub cape: CapeState,
    /// `isInvisible`: no cape.
    pub invisible: bool,
}

impl AvatarBack {
    /// The frame's [`BackPose`].
    #[must_use]
    pub fn pose(&self, partial: f32, input: CapeInput) -> BackPose {
        BackPose {
            elytra_rot: self.elytra.rot(partial),
            cape: CapeState::extract(self.cloak.cloak(partial), input),
            invisible: false,
        }
    }
}

/// `Quaternionf.rotateX/Y/Z`'s turn of `radians` about `axis`.
fn turn(axis: Vec3, radians: f32) -> Quat {
    let (sin, cos) = angle::half_angle(radians);
    let v = axis * sin;
    Quat::from_xyzw(v.x, v.y, v.z, cos)
}

/// `PlayerCapeModel`: the cape hung on the body.
pub struct PlayerCapeModel {
    model: Model,
    cape: PartId,
}

impl Default for PlayerCapeModel {
    fn default() -> Self {
        Self::new()
    }
}

impl PlayerCapeModel {
    /// `PlayerCapeModel.createCapeLayer`: the cape alone, posed from the body's matrix.
    #[must_use]
    pub fn new() -> Self {
        let mut root = PartDefinition::root();
        root.add_or_replace_child(
            "cape",
            vec![Cube::new((0.0, 0.0), (-5.0, 0.0, -1.0), (10.0, 16.0, 1.0)).tex_scaled(1.0, 0.5)],
            Pose::offset_rotation((0.0, 0.0, 2.0), (0.0, PI, 0.0)),
        );
        let model = Model::bake(&LayerDefinition::new(root, 64.0, 64.0));
        let cape = model.part("cape");
        Self { model, cape }
    }

    #[must_use]
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// `PlayerCapeModel.setupAnim`'s turn of the cape.
    #[must_use]
    pub fn pose(&self, cape: CapeState) -> ModelPose {
        let mut pose = self.model.initial_pose();
        let rotation = turn(Vec3::Y, -PI)
            * turn(Vec3::X, (6.0 + cape.lean / 2.0 + cape.flap) * DEG_TO_RAD)
            * turn(Vec3::Z, cape.lean2 / 2.0 * DEG_TO_RAD)
            * turn(Vec3::Y, (180.0 - cape.lean2 / 2.0) * DEG_TO_RAD);
        rotate_by(&mut pose[self.cape].pose, rotation);
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standing(position: DVec3) -> CapeInput {
        CapeInput {
            position,
            body_yaw: 0.0,
            fall_flying_time: 0.0,
            bob: 0.0,
            walk_distance: 0.0,
        }
    }

    #[test]
    fn the_cloak_trails_a_quarter_of_the_way_and_jumps_after_a_teleport() {
        let mut cloak = CloakState::default();
        cloak.tick(DVec3::new(4.0, 0.0, 0.0));
        assert_eq!(cloak.cloak(1.0), DVec3::new(1.0, 0.0, 0.0));
        assert_eq!(cloak.cloak(0.5), DVec3::new(0.5, 0.0, 0.0));
        cloak.tick(DVec3::new(100.0, 0.0, 0.0));
        assert_eq!(cloak.cloak(0.0), DVec3::new(100.0, 0.0, 0.0));
        cloak.update_bob(0.1);
        assert!((cloak.bob(1.0) - 0.04).abs() < 1e-7);
        cloak.reset_bob();
        assert_eq!(cloak.bob(1.0), 0.0);
        assert_eq!(
            bob_target(true, false, false, DVec3::new(3.0, 1.0, 4.0)),
            0.1
        );
        assert_eq!(bob_target(false, false, false, DVec3::X), 0.0);
    }

    #[test]
    fn walking_forward_lifts_the_cape_behind() {
        // Melon's yaw 0 faces north (-z); the cloak lags to the south.
        let lagging = CapeState::extract(DVec3::new(0.0, 0.0, 0.5), standing(DVec3::ZERO));
        assert!((lagging.lean - 50.0).abs() < 1e-3, "{lagging:?}");
        assert!(lagging.lean2.abs() < 1e-3);
        let ahead = CapeState::extract(DVec3::new(0.0, 0.0, -0.5), standing(DVec3::ZERO));
        assert_eq!(ahead.lean, 0.0);
        let falling = CapeState::extract(DVec3::new(0.0, 1.0, 0.0), standing(DVec3::ZERO));
        assert_eq!(falling.flap, 10.0);
        let gliding = CapeState::extract(
            DVec3::new(0.0, 0.0, 0.5),
            CapeInput {
                fall_flying_time: 10.0,
                ..standing(DVec3::ZERO)
            },
        );
        assert_eq!(gliding.lean, 0.0);
    }

    #[test]
    fn a_still_cape_hangs_six_degrees_out() {
        let model = PlayerCapeModel::new();
        let pose = model.pose(CapeState::default());
        let rotation = pose[model.cape].pose.rotation;
        // Turned back to face the body's back, tipped out six degrees.
        let m = glam::Mat3::from_euler(glam::EulerRot::ZYX, rotation.z, rotation.y, rotation.x);
        let down = m * Vec3::Y;
        assert!(
            (down.z - angle::sin(6.0 * DEG_TO_RAD)).abs() < 1e-4,
            "{down}"
        );
    }
}
