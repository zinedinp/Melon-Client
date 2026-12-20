//! Levitation and slow falling: what they change in `travelInAir` and the fall distance.

use crate::player::{PlayerFlag, PlayerState};

/// `LivingEntity.travelInAir`: the vertical speed drifts toward `0.05` per level instead of falling.
pub(in crate::player) fn levitated(vy: f64, amplifier: i32) -> f64 {
    vy + (0.05 * f64::from(amplifier.saturating_add(1)) - vy) * 0.2
}

impl PlayerState {
    /// `LivingEntity.aiStep`: slow falling and levitation forget the fall (`resetFallDistance`).
    pub(super) fn reset_fall_while_floating(&mut self) {
        if self.flags.on(PlayerFlag::SlowFalling) || self.levitation.is_some() {
            self.fall_distance = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levitation_drifts_up_to_its_level_and_forgets_the_fall() {
        let mut vy = -1.0;
        for _ in 0..200 {
            vy = levitated(vy, 1) * f64::from(0.98_f32);
        }
        assert!(vy > 0.08 && vy < 0.1, "{vy}");
        let mut p = PlayerState::new(glam::DVec3::ZERO);
        p.fall_distance = 5.0;
        p.levitation = Some(0);
        p.reset_fall_while_floating();
        assert_eq!(p.fall_distance, 0.0);
    }
}
