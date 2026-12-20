//! A boat over a bubble column, as every client shows it: the rock of
//! `AbstractBoat.tickBubbleColumn`, the tilt `AbstractBoatRenderer` draws
//! from it, and `onAboveBubbleColumn`'s odd splash.

use glam::{DVec3, Mat4, Vec4};

use super::bubble_column;
use crate::inside_blocks::{self, Movement};
use crate::level::Level;
use crate::physics::Aabb;
use melon_core::math::angle::DEG_TO_RAD;
use miraculix::cast::Cast;

/// `bubbleMultiplier`, `bubbleAngle` and `bubbleAngleO`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wobble {
    multiplier: f32,
    angle: f32,
    prev_angle: f32,
}

impl Wobble {
    /// `tickBubbleColumn`'s client half: it rocks while `DATA_ID_BUBBLE_TIME`
    /// is up, `age` being its `tickCount`.
    pub(crate) fn tick(&mut self, bubble_time: i32, age: u32) {
        self.multiplier += if bubble_time > 0 { 0.05 } else { -0.1 };
        self.multiplier = self.multiplier.clamp(0.0, 1.0);
        self.prev_angle = self.angle;
        let wave = (0.5 * f64::from(age)).sin().nearest_as::<f32>();
        self.angle = 10.0 * wave * self.multiplier;
    }

    /// `getBubbleAngle(partialTicks)`, in degrees.
    #[must_use]
    pub fn angle(&self, partial: f32) -> f32 {
        self.prev_angle + (self.angle - self.prev_angle) * partial
    }
}

/// `Quaternionf.setAngleAxis(angle, 1, 0, 1)` put on a pose: the axis is
/// not normalised, so JOML's matrix of it tilts and stretches the boat a little.
#[must_use]
pub fn tilt(degrees: f32) -> Mat4 {
    let half = f64::from(degrees * DEG_TO_RAD) * 0.5;
    let s = half.sin();
    let (x, z) = (s.nearest_as::<f32>(), s.nearest_as::<f32>());
    let w = half.cos().nearest_as::<f32>();
    let (w2, x2, z2) = (w * w, x * x, z * z);
    let (dzw, dxz, dxw) = (2.0 * z * w, 2.0 * x * z, 2.0 * x * w);
    Mat4::from_cols(
        Vec4::new(w2 + x2 - z2, dzw, dxz, 0.0),
        Vec4::new(-dzw, w2 - z2 - x2, dxw, 0.0),
        Vec4::new(dxz, -dxw, z2 - x2 + w2, 0.0),
        Vec4::W,
    )
}

/// `onAboveBubbleColumn` on the client, rolled from the boat's random: a
/// splash (sound and particle) one time in a hundred, out of the water.
pub(crate) fn splashes(
    random: &mut melon_core::util::random::JavaRandom,
    under_water: bool,
) -> Option<Splash> {
    if under_water || random.next_int(100) != 0 {
        return None;
    }
    let pitch = 0.8 + 0.4 * random.next_float();
    let (dx, dz) = (random.next_float(), random.next_float());
    Some(Splash { pitch, dx, dz })
}

/// How many bubble column tops a boat of that size passed going `from`
/// `to` (`BubbleColumnBlock.entityInside` asking `onAboveBubbleColumn`).
pub(crate) fn column_tops(
    level: &Level,
    from: DVec3,
    to: DVec3,
    (width, height): (f64, f64),
) -> u32 {
    let mut tops = 0;
    let moves = [Movement {
        from,
        to,
        asked: None,
    }];
    inside_blocks::check_inside_blocks(&moves, width, height, &mut |cell, from, to, at_target| {
        let min = DVec3::new(f64::from(cell.0), f64::from(cell.1), f64::from(cell.2));
        let cell_box = Aabb {
            min,
            max: min + DVec3::ONE,
        };
        let precise = from.distance_squared(to) > 0.999_990_000_000_252_6_f64.powi(2)
            || at_target.intersects(&cell_box);
        if precise && bubble_column::column_at(level, cell).is_some_and(|(_, top)| top) {
            tops += 1;
        }
        true
    });
    tops
}

/// What one splash rolled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Splash {
    pub pitch: f32,
    /// The particle's offset from the boat, `nextFloat` each.
    pub dx: f32,
    pub dz: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tilt_turns_about_the_diagonal_and_grows_a_little() {
        let m = tilt(10.0);
        let axis = m.transform_vector3(glam::Vec3::new(1.0, 0.0, 1.0));
        let s2 = (5.0_f32 * DEG_TO_RAD).sin().powi(2);
        assert!((axis.x - (1.0 + s2)).abs() < 1e-5, "{axis}");
        assert!(axis.y.abs() < 1e-5);
        assert_eq!(tilt(0.0), Mat4::IDENTITY);
    }

    #[test]
    fn it_rocks_only_while_the_column_pushes() {
        let mut wobble = Wobble::default();
        for age in 0..30 {
            wobble.tick(60, age);
        }
        assert!(wobble.angle(1.0).abs() > 0.0);
        for age in 30..50 {
            wobble.tick(0, age);
        }
        assert_eq!(wobble.angle(1.0), 0.0);
    }
}
