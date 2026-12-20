//! `ItemBasedSteering`: the boost a pig or strider gets from its stick.
//! The boost's length is the synced `DATA_BOOST_TIME`.

use melon_core::math::angle;
use miraculix::cast::Cast;

/// `ItemBasedSteering`'s own fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemSteering {
    boosting: bool,
    boost_time: i32,
}

impl ItemSteering {
    /// `onSynced`: the server set the boost's length, `total`.
    pub(crate) fn on_synced(&mut self, total: i32) {
        if total > 0 {
            self.boosting = true;
            self.boost_time = 0;
        } else {
            self.boosting = false;
        }
    }

    /// `tickBoost`; a boost that ran out sets `total` to 0 on the client too.
    pub(crate) fn tick_boost(&mut self, total: &mut i32) {
        if self.boosting {
            let time = self.boost_time;
            self.boost_time += 1;
            if time > *total {
                self.boosting = false;
                *total = 0;
            }
        }
    }

    /// `boostFactor`.
    pub(crate) fn boost_factor(self, total: i32) -> f32 {
        if self.boosting {
            let progress = self.boost_time.nearest_as::<f32>() / total.nearest_as::<f32>();
            1.0 + 1.15 * angle::sin(progress * std::f32::consts::PI)
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_boost_peaks_halfway_and_ends_after_its_length() {
        let mut steering = ItemSteering::default();
        let mut total = 140;
        steering.on_synced(total);
        for _ in 0..70 {
            steering.tick_boost(&mut total);
        }
        assert!((steering.boost_factor(total) - 2.15).abs() < 1e-3);
        for _ in 0..72 {
            steering.tick_boost(&mut total);
        }
        assert_eq!(total, 0);
        assert_eq!(steering.boost_factor(total), 1.0);
    }
}
