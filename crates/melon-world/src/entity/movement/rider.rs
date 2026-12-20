//! What a boat does to the look of the player in it.

use melon_core::math::wrap_degrees;

/// `AbstractBoat.clampRotation`'s widest look off the boat's heading.
const MAX_TURN: f32 = 105.0;

/// `AbstractBoat.clampRotation` for a player: `yaw`, at most
/// [`MAX_TURN`] degrees off `boat_yaw` (any convention, the same for both).
#[must_use]
pub fn clamp_to_boat(yaw: f32, boat_yaw: f32) -> f32 {
    let delta = wrap_degrees(yaw - boat_yaw);
    yaw + delta.clamp(-MAX_TURN, MAX_TURN) - delta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rider_looks_at_most_105_degrees_aside() {
        assert!((clamp_to_boat(12.0, 0.0) - 12.0).abs() < 1e-5);
        assert!((clamp_to_boat(150.0, 0.0) - 105.0).abs() < 1e-4);
        assert!(
            (clamp_to_boat(-150.0, 350.0) + 115.0).abs() < 1e-3,
            "across the wrap"
        );
    }
}
