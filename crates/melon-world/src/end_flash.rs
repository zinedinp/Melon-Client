//! Vanilla `EndFlashState`: the End sky's flashes and the light they add.

use melon_core::math::angle;
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;

/// `FLASH_INTERVAL_IN_TICKS`.
const INTERVAL: i64 = 600;
/// `MAX_FLASH_OFFSET_IN_TICKS`.
const MAX_OFFSET: i32 = 200;
/// `MIN_FLASH_DURATION_IN_TICKS` and `MAX_FLASH_DURATION_IN_TICKS`.
const MIN_DURATION: i32 = 100;
const MAX_DURATION: i32 = 380;

/// One flash cycle every `INTERVAL` ticks of the dimension's clock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EndFlash {
    seed: i64,
    offset: i32,
    duration: i32,
    intensity: f32,
    old_intensity: f32,
    x_angle: f32,
    y_angle: f32,
}

impl EndFlash {
    /// `EndFlashState.tick` with the dimension's default clock.
    pub fn tick(&mut self, clock: i64) {
        self.parameters(clock);
        self.old_intensity = self.intensity;
        self.intensity = self.intensity_at(clock);
    }

    /// `calculateFlashParameters`: a new flash each interval.
    fn parameters(&mut self, clock: i64) {
        let seed = clock / INTERVAL;
        if seed == self.seed {
            return;
        }
        let mut random = JavaRandom::new(seed);
        random.next_float();
        self.offset = random.next_int(MAX_OFFSET + 1);
        let longest = MAX_DURATION.min(INTERVAL.wrapping_as::<i32>() - self.offset);
        self.duration = MIN_DURATION + random.next_int(longest - MIN_DURATION + 1);
        self.x_angle = random.next_float() * 70.0 - 60.0;
        self.y_angle = random.next_float() * 360.0 - 180.0;
        self.seed = seed;
    }

    /// `calculateIntensity`: a sine hump over the flash.
    fn intensity_at(&self, clock: i64) -> f32 {
        let within = (clock % INTERVAL) as i32;
        if self.duration == 0 || within < self.offset || within > self.offset + self.duration {
            return 0.0;
        }
        angle::sin(
            (within - self.offset).nearest_as::<f32>() * angle::PI
                / self.duration.nearest_as::<f32>(),
        )
    }

    /// `getIntensity`.
    #[must_use]
    pub fn intensity(&self, partial: f32) -> f32 {
        self.old_intensity + (self.intensity - self.old_intensity) * partial
    }

    /// `flashStartedThisTick`.
    #[cfg(test)]
    pub(crate) fn started_this_tick(&self) -> bool {
        self.intensity > 0.0 && self.old_intensity <= 0.0
    }

    /// `getXAngle` and `getYAngle`: where the flash is in the sky, degrees.
    #[must_use]
    pub fn angles(&self) -> (f32, f32) {
        (self.x_angle, self.y_angle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_interval_flashes_once_within_its_bounds() {
        let mut flash = EndFlash::default();
        let (mut lit, mut starts) = (0, 0);
        for clock in 600..1200 {
            flash.tick(clock);
            lit += i32::from(flash.intensity(1.0) > 0.0);
            starts += i32::from(flash.started_this_tick());
        }
        assert_eq!(starts, 1);
        assert!((MIN_DURATION - 1..=MAX_DURATION).contains(&lit), "{lit}");
        let (x, y) = flash.angles();
        assert!((-60.0..=10.0).contains(&x) && (-180.0..=180.0).contains(&y));
    }

    #[test]
    fn the_same_clock_gives_the_same_flash() {
        let (mut a, mut b) = (EndFlash::default(), EndFlash::default());
        for clock in 5_000..5_600 {
            a.tick(clock);
            b.tick(clock);
            assert_eq!(a, b);
        }
    }
}
