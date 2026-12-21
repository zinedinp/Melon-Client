//! An invisible illusioner's mirror images (`Illusioner.clientSideIllusionOffsets`).

use glam::DVec3;
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;

/// How many images an invisible illusioner shows.
pub const IMAGES: usize = 4;

/// `Illusioner.clientSideIllusionTicks` and `clientSideIllusionOffsets`: where the images
/// were and are going, and the ticks of the move left.
#[derive(Clone, Debug, Default)]
pub struct Illusion {
    ticks: i32,
    from: [DVec3; IMAGES],
    to: [DVec3; IMAGES],
}

impl Illusion {
    /// `Illusioner.aiStep` on the client while invisible, after `hurtTime` stepped: whether
    /// the images spread out anew (with clouds and `illusioner.mirror_move`).
    pub fn tick(
        &mut self,
        (hurt_time, hurt_duration): (i32, i32),
        tick_count: i32,
        random: &mut JavaRandom,
    ) -> bool {
        self.ticks = (self.ticks - 1).max(0);
        if hurt_time == 1 || tick_count % 1200 == 0 {
            self.ticks = 3;
            for (from, to) in self.from.iter_mut().zip(&mut self.to) {
                *from = *to;
                let x = f64::from(-6.0 + random.next_int(13).nearest_as::<f32>()) * 0.5;
                let y = f64::from((random.next_int(6) - 4).max(0));
                let z = f64::from(-6.0 + random.next_int(13).nearest_as::<f32>()) * 0.5;
                *to = DVec3::new(x, y, z);
            }
            return true;
        }
        if hurt_time == hurt_duration - 1 {
            self.ticks = 3;
            self.from = self.to;
            self.to = [DVec3::ZERO; IMAGES];
        }
        false
    }

    /// `Illusioner.getIllusionOffsets`.
    #[must_use]
    pub fn offsets(&self, partial: f32) -> [DVec3; IMAGES] {
        if self.ticks <= 0 {
            return self.to;
        }
        let scale = (f64::from((self.ticks.nearest_as::<f32>() - partial) / 3.0)).powf(0.25);
        std::array::from_fn(|i| self.to[i] * (1.0 - scale) + self.from[i] * scale)
    }
}

/// `IllusionerRenderer.submit`'s wobble of image `index` at `age_in_ticks`.
#[must_use]
pub fn wobble(index: usize, age_in_ticks: f32) -> DVec3 {
    use melon_core::math::angle;
    let i = index.nearest_as::<f32>();
    DVec3::new(
        f64::from(angle::cos(i + age_in_ticks * 0.5)) * 0.025,
        f64::from(angle::cos(i + age_in_ticks * 0.75)) * 0.0125,
        f64::from(angle::cos(i + age_in_ticks * 0.7)) * 0.025,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hit_spreads_the_images_and_the_end_of_it_gathers_them() {
        let mut illusion = Illusion::default();
        let mut random = JavaRandom::new(1);
        assert!(illusion.tick((1, 10), 5, &mut random), "hurtTime 1");
        let spread = illusion.to;
        assert!(
            spread
                .iter()
                .all(|o| o.x.abs() <= 3.0 && (0.0..=1.0).contains(&o.y))
        );
        assert_eq!(
            illusion.offsets(0.0)[0],
            DVec3::ZERO,
            "still at the old places"
        );
        assert!(!illusion.tick((9, 10), 6, &mut random));
        assert_eq!(illusion.offsets(0.0), spread, "on its way home");
        assert_eq!(illusion.to, [DVec3::ZERO; IMAGES]);
    }
}
