//! The firework boost: a rocket attached to a glider pushes it along the look.

use crate::player::{PlayerFlag, PlayerState};
use glam::DVec3;

/// `FireworkRocketEntity.tick`'s push on the movement of the glider it is attached to.
fn boosted(movement: DVec3, look: DVec3) -> DVec3 {
    movement + (look * 0.1 + (look * 1.5 - movement) * 0.5)
}

impl PlayerState {
    /// `FireworkRocketEntity.tick` for one rocket attached to this player: pushes only while gliding.
    pub fn boost_by_rocket(&mut self) {
        if !self.flags.on(PlayerFlag::Gliding) {
            return;
        }
        let look = self.look_angles().view_vector();
        let look = DVec3::new(look.x.into(), look.y.into(), look.z.into());
        self.velocity = boosted(self.velocity, look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::forward_vector_for;

    #[test]
    fn a_rocket_pulls_a_glider_toward_one_and_a_half_blocks_along_the_look() {
        let mut p = PlayerState::new(DVec3::ZERO);
        p.velocity = DVec3::new(0.0, -0.4, 0.2);
        p.boost_by_rocket();
        assert_eq!(p.velocity, DVec3::new(0.0, -0.4, 0.2), "not gliding");
        p.set_gliding(true);
        // Melon's yaw 0 looks north: -z.
        p.boost_by_rocket();
        let look_z = f64::from(forward_vector_for(0.0, 0.0).z);
        let want = 0.2 + (look_z * 0.1 + (look_z * 1.5 - 0.2) * 0.5);
        assert!((p.velocity.z - want).abs() < 1e-12, "{}", p.velocity);
        assert!((p.velocity.y - (-0.4 + 0.2)).abs() < 1e-6, "{}", p.velocity);
    }
}
