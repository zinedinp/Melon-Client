//! The player's pose (`Player.updatePlayerPose`) and the size it gives the box.

use crate::game_mode::Ability;
use crate::level::Level;
use crate::physics::{self, Aabb};
use crate::player::{
    CROUCH_EYE_HEIGHT, CROUCH_HEIGHT, EYE_HEIGHT, HEIGHT, PlayerFlag, PlayerState, SLEEPING_SIZE,
    SWIM_EYE_HEIGHT, SWIM_HEIGHT, WIDTH,
};
use miraculix::cast::Cast;

/// `Pose`, the ones a player takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pose {
    #[default]
    Standing,
    FallFlying,
    Sleeping,
    Swimming,
    SpinAttack,
    Crouching,
    Dying,
}

impl Pose {
    /// `Avatar.POSES`: width, height and eye height before the scale.
    fn dimensions(self) -> (f64, f64, f32) {
        match self {
            Self::Standing => (WIDTH, HEIGHT, EYE_HEIGHT),
            Self::FallFlying | Self::Swimming | Self::SpinAttack => {
                (WIDTH, SWIM_HEIGHT, SWIM_EYE_HEIGHT)
            }
            Self::Crouching => (WIDTH, CROUCH_HEIGHT, CROUCH_EYE_HEIGHT),
            Self::Sleeping => {
                let size = f64::from(SLEEPING_SIZE);
                (size, size, SLEEPING_SIZE)
            }
            Self::Dying => {
                let size = f64::from(SLEEPING_SIZE);
                (size, size, EYE_HEIGHT)
            }
        }
    }

    /// `Pose.id`; the poses no player has are sized as standing (`POSES.getOrDefault`).
    fn of_id(id: i32) -> Self {
        match id {
            1 => Self::FallFlying,
            2 => Self::Sleeping,
            3 => Self::Swimming,
            4 => Self::SpinAttack,
            5 => Self::Crouching,
            7 => Self::Dying,
            _ => Self::Standing,
        }
    }
}

impl PlayerState {
    /// `LivingEntity.getDimensions`: sleeping is a fixed size, the rest scales.
    pub(in crate::player) fn pose_dimensions(&self, pose: Pose) -> (f64, f64, f32) {
        let (width, height, eye) = pose.dimensions();
        if matches!(pose, Pose::Sleeping | Pose::Dying) {
            return (width, height, eye);
        }
        let scale = self.scale();
        (
            width * scale,
            height * scale,
            eye * scale.nearest_as::<f32>(),
        )
    }

    /// `Entity.getPose`.
    #[must_use]
    pub fn pose(&self) -> Pose {
        self.pose
    }

    /// The server's `DATA_POSE` for this player (`SynchedEntityData.assignValues`); the next
    /// tick's end sets it again.
    pub fn set_server_pose(&mut self, id: i32) {
        self.pose = Pose::of_id(id);
    }

    /// `Player.getDesiredPose`, with `shift` the sneak key.
    fn desired_pose(&self, shift: bool) -> Pose {
        if self.bed.is_some() {
            Pose::Sleeping
        } else if self.flags.on(PlayerFlag::Swimming) {
            Pose::Swimming
        } else if self.flags.on(PlayerFlag::Gliding) {
            Pose::FallFlying
        } else if self.spin_ticks > 0 {
            Pose::SpinAttack
        } else if shift && !self.abilities.flags.on(Ability::Flying) {
            Pose::Crouching
        } else {
            Pose::Standing
        }
    }

    /// `Player.canPlayerFitWithinBlocksAndEntitiesWhen`: the blocks, and the entity and border
    /// boxes gathered for this tick's move.
    pub(in crate::player) fn fits_in_pose(&self, level: &Level, pose: Pose) -> bool {
        let (width, height, _) = self.pose_dimensions(pose);
        let region = Aabb::at_feet(self.feet, width, height).deflate(1.0e-7);
        physics::no_collision(level, &region)
            && !self.colliders.iter().any(|c| c.intersects(&region))
    }

    /// `Player.updatePlayerPose`, at the end of the tick: the wanted pose,
    /// else crouching, else swimming (crawling) where it doesn't fit.
    pub fn update_player_pose(&mut self, level: &Level, shift: bool) {
        if !self.fits_in_pose(level, Pose::Swimming) {
            return;
        }
        let desired = self.desired_pose(shift);
        self.pose = if self.flags.on(PlayerFlag::Spectator)
            || self.flags.on(PlayerFlag::Riding)
            || self.fits_in_pose(level, desired)
        {
            desired
        } else if self.fits_in_pose(level, Pose::Crouching) {
            Pose::Crouching
        } else {
            Pose::Swimming
        };
    }

    /// `Player.updatePlayerPose` on a vehicle, where the wanted pose is taken whatever the
    /// blocks.
    pub(in crate::player) fn update_ride_pose(&mut self) {
        self.pose = self.desired_pose(false);
    }

    /// `Entity.isVisuallySwimming`: lying flat, swimming or crawling.
    pub(in crate::player) fn lying_flat(&self) -> bool {
        self.pose == Pose::Swimming
            || (self.pose == Pose::FallFlying && !self.flags.on(PlayerFlag::Gliding))
    }

    /// `LocalPlayer.isMovingSlowly`: crouching, or crawling (`isVisuallyCrawling`).
    pub(in crate::player) fn moving_slowly(&self) -> bool {
        self.flags.on(PlayerFlag::Crouching)
            || (self.pose == Pose::Swimming && !self.flags.on(PlayerFlag::InWater))
    }
}
