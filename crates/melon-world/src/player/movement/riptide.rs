//! The riptide spin (`autoSpinAttackTicks`).

use crate::level::Level;
use crate::physics::Aabb;
use crate::player::mode::impulse;
use crate::player::{PlayerFlag, PlayerState};
use glam::DVec3;

impl PlayerState {
    /// `startAutoSpinAttack` for the riptide throw, from the release.
    pub fn start_riptide(&mut self, level: &Level, enchantment: u32) {
        let strength = impulse::riptide_strength(enchantment);
        let look = self.look_angles().view_vector();
        let len = look.length();
        let push = look * (strength / len);
        self.velocity += DVec3::new(push.x.into(), push.y.into(), push.z.into());
        self.spin_ticks = impulse::RIPTIDE_SPIN_TICKS;
        if self.flags.on(PlayerFlag::OnGround) {
            let up = DVec3::new(0.0, f64::from(1.199_999_9_f32), 0.0);
            let moved = crate::physics::collide(
                level,
                &self.colliders,
                self.bounding_box(),
                up,
                self.attributes.step_height(),
                true,
            );
            self.feet += moved;
            self.flags.set(PlayerFlag::OnGround, false);
        }
    }

    /// `LivingEntity.isAutoSpinAttack`.
    #[cfg(test)]
    pub(crate) fn spin_attacking(&self) -> bool {
        self.spin_ticks > 0
    }

    /// The server's word on living flag 4 going off (the spin it ended).
    pub fn end_spin_attack(&mut self) {
        self.spin_ticks = 0;
    }

    /// The box the last tick swept while spinning, to be tested for what it hit.
    pub fn take_spin_sweep(&mut self) -> Option<Aabb> {
        self.spin_sweep.take()
    }

    /// `checkAutoSpinAttack` once the game knows whether a living entity was hit.
    pub fn resolve_spin_attack(&mut self, hit_living: bool) {
        if hit_living {
            self.spin_ticks = 0;
            self.velocity *= -0.2;
        } else if self.flags.on(PlayerFlag::HorizontalCollision) {
            self.spin_ticks = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_bounces_the_spin_back_and_a_wall_ends_it() {
        let mut p = PlayerState::new(DVec3::ZERO);
        p.spin_ticks = 10;
        p.velocity = DVec3::new(1.0, 0.0, 0.0);
        p.resolve_spin_attack(true);
        assert!(!p.spin_attacking());
        assert!((p.velocity.x + 0.2).abs() < 1e-9);
        p.spin_ticks = 10;
        p.flags.set(PlayerFlag::HorizontalCollision, true);
        p.resolve_spin_attack(false);
        assert!(!p.spin_attacking());
    }
}
