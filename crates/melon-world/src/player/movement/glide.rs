//! Elytra gliding (`travelFallFlying`).

use super::state::{MoveState, Travel, priority};
use crate::game_mode::Ability;
use crate::level::Level;
use crate::player::mode::glide;
use crate::player::{MoveMode, PlayerFlag, PlayerState};
use glam::DVec3;
use melon_core::math::angle;

/// `LivingEntity.updateFallFlyingMovement`.
fn fall_flying_step(movement: DVec3, look: DVec3, lean: f32, gravity: f64) -> DVec3 {
    let look_horizontal = (look.x * look.x + look.z * look.z).sqrt();
    let move_horizontal = (movement.x * movement.x + movement.z * movement.z).sqrt();
    let lift = angle::sin_cos_double(f64::from(lean)).1.powi(2);
    let mut v = movement;
    v.y += gravity * (-1.0 + lift * glide::LIFT_FACTOR);
    if v.y < 0.0 && look_horizontal > 0.0 {
        let convert = v.y * -glide::DIVE_CONVERSION * lift;
        v += DVec3::new(
            look.x * convert / look_horizontal,
            convert,
            look.z * convert / look_horizontal,
        );
    }
    if lean < 0.0 && look_horizontal > 0.0 {
        let convert = move_horizontal * -f64::from(angle::sin(lean)) * glide::CLIMB_CONVERSION;
        v += DVec3::new(
            -look.x * convert / look_horizontal,
            convert * glide::CLIMB_LIFT,
            -look.z * convert / look_horizontal,
        );
    }
    if look_horizontal > 0.0 {
        v.x += (look.x / look_horizontal * move_horizontal - v.x) * glide::STEER;
        v.z += (look.z / look_horizontal * move_horizontal - v.z) * glide::STEER;
    }
    DVec3::new(
        v.x * glide::DRAG.0,
        v.y * glide::DRAG.1,
        v.z * glide::DRAG.2,
    )
}

/// Elytra flight; starts on the jump key's rising edge in the air.
pub(super) struct Glide;

impl MoveState for Glide {
    fn mode(&self, _: &PlayerState) -> MoveMode {
        MoveMode::Glide
    }

    fn priority(&self) -> i32 {
        priority::GLIDE
    }

    /// `LocalPlayer.aiStep`: only the start is the client's; the end comes
    /// with the server's flag.
    fn update(&mut self, player: &mut PlayerState, env: &Travel) {
        if env.input.jump
            && !player.flags.on(PlayerFlag::ToggledFlight)
            && !env.was_jumping
            && !player.flags.on(PlayerFlag::OnClimbable)
        {
            player.try_start_fall_flying(env.fluid().is_some());
        }
    }

    /// On a ladder the land state takes over and ends the glide.
    fn active(&self, player: &PlayerState, env: &Travel) -> bool {
        player.flags.on(PlayerFlag::Gliding)
            && !player.flags.on(PlayerFlag::OnClimbable)
            && env.fluid().is_none()
    }

    fn travel(&mut self, player: &mut PlayerState, env: &Travel) {
        player.travel_fall_flying(env.level, env.input.sneak);
    }
}

impl PlayerState {
    /// Whether a slot holds a glider it can be used in (`LivingEntity.canGlideUsing` over `EquipmentSlot.VALUES`).
    pub fn set_glider_worn(&mut self, worn: bool) {
        self.flags.set(PlayerFlag::GliderWorn, worn);
    }

    /// `Entity.isFallFlying`.
    #[must_use]
    pub fn gliding(&self) -> bool {
        self.flags.on(PlayerFlag::Gliding)
    }

    /// The server's word on the shared flag.
    pub fn set_gliding(&mut self, gliding: bool) {
        // `LocalPlayer.onSyncedDataUpdated`: the flag turning on starts the
        // `ElytraOnPlayerSoundInstance` unless the last `aiStep` glided.
        if gliding && !self.flags.on(PlayerFlag::Gliding) && !self.flags.on(PlayerFlag::WasGliding)
        {
            self.flags.set(PlayerFlag::GlideSoundPending, true);
        }
        self.flags.set(PlayerFlag::Gliding, gliding);
    }

    /// Whether the elytra's wind sound is to start (`ElytraOnPlayerSoundInstance`).
    pub fn take_glide_sound(&mut self) -> bool {
        self.flags.take(PlayerFlag::GlideSoundPending)
    }

    /// Whether the start of a glide is still to be sent to the server.
    pub fn take_glide_start(&mut self) -> bool {
        self.flags.take(PlayerFlag::GlideStartPending)
    }

    /// `Player.canGlide`: in the air, not flying, riding or levitating, with a glider on.
    fn can_glide(&self) -> bool {
        !self.abilities.flags.on(Ability::Flying)
            && !self.flags.on(PlayerFlag::OnGround)
            && !self.flags.on(PlayerFlag::Riding)
            && self.levitation.is_none()
            && self.flags.on(PlayerFlag::GliderWorn)
    }

    /// `Player.tryToStartFallFlying`, on the jump key's rising edge.
    fn try_start_fall_flying(&mut self, in_liquid: bool) -> bool {
        if self.flags.on(PlayerFlag::Gliding) || !self.can_glide() || in_liquid {
            return false;
        }
        self.set_gliding(true);
        self.flags.set(PlayerFlag::GlideStartPending, true);
        true
    }

    /// `LivingEntity.updateFallFlying` on the client: only `checkFallDistanceAccumulation`.
    pub(super) fn update_fall_flying(&mut self) {
        if self.flags.on(PlayerFlag::Gliding) && self.velocity.y > -0.5 && self.fall_distance > 1.0
        {
            self.fall_distance = 1.0;
        }
    }

    /// `LivingEntity.travelFallFlying` off a ladder.
    pub(super) fn travel_fall_flying(&mut self, level: &Level, sneaking: bool) {
        let look = self.look_angles().view_vector();
        let lean = self.pitch_degrees * angle::DEG_TO_RAD;
        self.velocity = fall_flying_step(
            self.velocity,
            DVec3::new(look.x.into(), look.y.into(), look.z.into()),
            lean,
            self.effective_gravity(),
        );
        self.move_colliding(level, sneaking);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::forward_vector_for;

    fn look(yaw: f32, pitch: f32) -> DVec3 {
        let v = forward_vector_for(yaw, pitch);
        DVec3::new(v.x.into(), v.y.into(), v.z.into())
    }

    #[test]
    fn a_level_glide_sinks_slowly_and_keeps_its_heading() {
        let l = look(0.0, 0.0);
        let v = fall_flying_step(DVec3::new(0.0, 0.0, -1.0), l, 0.0, 0.08);
        let expected = (-0.02 + 0.02 * 0.1) * f64::from(0.98_f32);
        assert!((v.y - expected).abs() < 1e-9, "{v}");
        assert!(v.z < -0.9);
    }

    #[test]
    fn a_dive_trades_height_for_speed() {
        let pitch = 60.0_f32;
        let l = look(0.0, pitch);
        let start = DVec3::new(0.0, -0.5, -0.2);
        let v = fall_flying_step(start, l, pitch * angle::DEG_TO_RAD, 0.08);
        assert!(v.z.abs() > start.z.abs(), "{v}");
    }

    #[test]
    fn a_climb_turns_speed_into_height() {
        let pitch = -40.0_f32;
        let l = look(0.0, pitch);
        let start = DVec3::new(0.0, 0.0, -1.5);
        let v = fall_flying_step(start, l, pitch * angle::DEG_TO_RAD, 0.08);
        assert!(v.y > 0.0, "{v}");
        assert!(v.z.abs() < start.z.abs() * 0.99, "{v}");
    }

    #[test]
    fn straight_down_has_no_heading_to_steer() {
        let l = look(0.0, 90.0);
        let v = fall_flying_step(DVec3::ZERO, l, 90.0 * angle::DEG_TO_RAD, 0.08);
        assert!(v.x.abs() < 1e-9 && v.z.abs() < 1e-9, "{v}");
        assert!(v.y < 0.0);
    }

    #[test]
    fn a_glide_needs_air_a_glider_and_no_levitation() {
        let mut p = PlayerState::new(DVec3::new(0.0, 80.0, 0.0));
        assert!(!p.try_start_fall_flying(false), "no glider");
        p.set_glider_worn(true);
        assert!(!p.try_start_fall_flying(true), "in a liquid");
        p.levitation = Some(1);
        assert!(!p.try_start_fall_flying(false), "levitating");
        p.levitation = None;
        assert!(p.try_start_fall_flying(false));
        assert!(p.gliding() && p.take_glide_start() && !p.take_glide_start());
        assert!(p.take_glide_sound() && !p.take_glide_sound());
    }
}
