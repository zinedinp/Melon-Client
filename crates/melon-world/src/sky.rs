//! Sky geometry.

use glam::{Mat3, Mat4, Vec3};

use crate::clock::Environment;
use crate::geometry;
use crate::mesh::WorldVertex;
use melon_core::math::angle::{self, HALF_PI, PI, Rotation, TAU};
use melon_core::util::random::JavaRandom;
use miraculix::cast::Cast;

/// `SkyRenderer.SUN_HEIGHT` / `MOON_HEIGHT`.
const BODY_HEIGHT: f32 = 100.0;
/// `SkyRenderer.SUN_SIZE`.
const SUN_SIZE: f32 = 30.0;
/// `SkyRenderer.MOON_SIZE`.
const MOON_SIZE: f32 = 20.0;
/// `SkyRenderer.STAR_COUNT`.
const STAR_COUNT: usize = 1500;
/// `SkyRenderer.SKY_DISC_RADIUS`.
const SKY_DISC_RADIUS: f32 = 512.0;
/// How far the sunrise's glow reaches: `SkyRenderer.buildSunriseFan`.
const SUNRISE_RADIUS: f32 = 120.0;

/// `SkyRenderer.applyCelestialBodyTransform` after the Y-90 / X-angle pose.
pub(crate) fn body_model(angle_radians: f32, height: f32, scale: f32) -> Mat4 {
    Mat4::rot_y_deg(-90.0)
        * Mat4::rot_x(angle_radians)
        * Mat4::from_translation(Vec3::new(0.0, height, 0.0))
        * Mat4::from_scale(Vec3::new(scale, 1.0, scale))
}

#[must_use]
pub fn sun_model(env: &Environment) -> Mat4 {
    body_model(env.sun_angle, BODY_HEIGHT, SUN_SIZE)
}

#[must_use]
pub fn moon_model(env: &Environment) -> Mat4 {
    body_model(env.moon_angle, BODY_HEIGHT, MOON_SIZE)
}

#[must_use]
pub fn star_model(env: &Environment) -> Mat4 {
    body_model(env.star_angle, 0.0, 1.0)
}

/// Camera view with the translation stripped, so the sky sits at infinity.
#[must_use]
pub fn rotation_view(view: Mat4) -> Mat4 {
    let mut rotation = view;
    rotation.w_axis.x = 0.0;
    rotation.w_axis.y = 0.0;
    rotation.w_axis.z = 0.0;
    rotation
}

/// `SkyRenderer.buildSkyDisc`: a fan of eight triangles around `(0, y, 0)`
#[must_use]
pub fn sky_disc(y: f32) -> Vec<WorldVertex> {
    let x = y.signum() * SKY_DISC_RADIUS;
    let ring = |degrees: i32| {
        let angle = (degrees.nearest_as::<f32>()).to_radians();
        [
            x * angle::cos(angle),
            y,
            SKY_DISC_RADIUS * angle::sin(angle),
        ]
    };
    let center = [0.0, y, 0.0];
    let corner = |at: [f32; 3]| WorldVertex::new(at, [0.0, 0.0], [1.0; 3]);
    let mut out = Vec::with_capacity(32);
    for degrees in (-180..180).step_by(45) {
        out.extend([center, ring(degrees), ring(degrees + 45), center].map(corner));
    }
    out
}

/// The sky below the disc's rim, for shader packs: a band round the eye
/// from the rim's height (as seen from the eye) down, closed by a disc
/// below, `radius` out; each face both ways round. A pack's
/// `gbuffers_skybasic` draws the whole sky on it where vanilla leaves
/// the frame's clear colour.
#[must_use]
pub fn horizon(radius: f32) -> Vec<WorldVertex> {
    const SEGMENTS: i32 = 16;
    // The disc's rim: 16 up at its radius.
    let top = radius * 16.0 / SKY_DISC_RADIUS;
    let bottom = -radius;
    let ring = |step: i32, y: f32| {
        let angle = (step.nearest_as::<f32>() * 360.0 / SEGMENTS.nearest_as::<f32>()).to_radians();
        [radius * angle::cos(angle), y, radius * angle::sin(angle)]
    };
    let corner = |at: [f32; 3]| WorldVertex::new(at, [0.0, 0.0], [1.0; 3]);
    let mut out = Vec::with_capacity(SEGMENTS as usize * 16);
    let mut both = |quad: [[f32; 3]; 4]| {
        out.extend(quad.map(corner));
        let [a, b, c, d] = quad;
        out.extend([d, c, b, a].map(corner));
    };
    for step in 0..SEGMENTS {
        both([
            ring(step, top),
            ring(step + 1, top),
            ring(step + 1, bottom),
            ring(step, bottom),
        ]);
        let center = [0.0, bottom, 0.0];
        both([center, ring(step, bottom), ring(step + 1, bottom), center]);
    }
    out
}

/// `SkyRenderer.buildSunriseFan`.
#[must_use]
pub fn sunrise_fan() -> Vec<WorldVertex> {
    const STEPS: usize = 16;
    let at = |at: [f32; 3], alpha: u8| {
        let mut v = WorldVertex::new(at, [0.0, 0.0], [1.0; 3]);
        v.color[3] = alpha;
        v
    };
    let center = at([0.0, 100.0, 0.0], 255);
    let ring = |i: usize| {
        let angle = i.nearest_as::<f32>() * TAU / STEPS.nearest_as::<f32>();
        at(
            [
                angle::sin(angle) * SUNRISE_RADIUS,
                angle::cos(angle) * SUNRISE_RADIUS,
                -angle::cos(angle) * 40.0,
            ],
            0,
        )
    };
    let mut out = Vec::with_capacity(STEPS * 4);
    for i in 0..STEPS {
        out.extend([center, ring(i), ring(i + 1), center]);
    }
    out
}

/// The sunrise fan's place for a sun at `sun_angle` radians.
#[must_use]
pub fn sunrise_model(sun_angle: f32, strength: f32) -> Mat4 {
    let flip = if angle::sin(sun_angle) < 0.0 {
        180.0f32
    } else {
        0.0
    };
    Mat4::rot_x_deg(90.0f32)
        * Mat4::rot_z_deg(flip + 90.0)
        * Mat4::from_scale(Vec3::new(1.0, 1.0, strength))
}

/// `SkyRenderer.buildEndSky`.
#[must_use]
pub fn end_sky_box() -> Vec<WorldVertex> {
    const TILES: usize = 16;
    const SHADE: f32 = 40.0 / 255.0;
    let face_poses = [
        Mat4::IDENTITY,
        Mat4::rot_x(HALF_PI),
        Mat4::rot_x(-HALF_PI),
        Mat4::rot_x(PI),
        Mat4::rot_z(HALF_PI),
        Mat4::rot_z(-HALF_PI),
    ];
    let mut out = Vec::with_capacity(6 * TILES * TILES * 4);
    for pose in face_poses {
        for tx in 0..TILES {
            for tz in 0..TILES {
                let x =
                    |i: usize| -100.0 + 200.0 * i.nearest_as::<f32>() / TILES.nearest_as::<f32>();
                let (x0, x1, z0, z1) = (x(tx), x(tx + 1), x(tz), x(tz + 1));
                for (px, pz, u, v) in [
                    (x0, z0, 0.0, 0.0),
                    (x0, z1, 0.0, 1.0),
                    (x1, z1, 1.0, 1.0),
                    (x1, z0, 1.0, 0.0),
                ] {
                    let at = pose.transform_point3(Vec3::new(px, -100.0, pz));
                    out.push(WorldVertex::new(at.to_array(), [u, v], [SHADE; 3]));
                }
            }
        }
    }
    out
}

/// Sun quad in the XZ plane (`SkyRenderer.buildCelestialQuad`).
#[must_use]
pub fn sun_quad() -> Vec<WorldVertex> {
    celestial_quad(false, [1.0, 1.0, 1.0])
}

/// Moon quad, UVs flipped (`SkyRenderer.buildMoonPhases`).
#[must_use]
pub fn moon_quad() -> Vec<WorldVertex> {
    celestial_quad(true, [1.0, 1.0, 1.0])
}

fn celestial_quad(flip_uv: bool, color: [f32; 3]) -> Vec<WorldVertex> {
    let (u0, u1, v0, v1) = if flip_uv {
        (1.0, 0.0, 1.0, 0.0)
    } else {
        (0.0, 1.0, 0.0, 1.0)
    };
    let mut out = Vec::with_capacity(4);
    geometry::push_quad(
        &mut out,
        [
            ([-1.0, 0.0, -1.0], [u0, v0]),
            ([1.0, 0.0, -1.0], [u1, v0]),
            ([1.0, 0.0, 1.0], [u1, v1]),
            ([-1.0, 0.0, 1.0], [u0, v1]),
        ],
        color,
        false,
    );
    out
}

/// `SkyRenderer.buildStars`, same count and size range.
#[must_use]
pub fn star_quads() -> Vec<WorldVertex> {
    let mut rng = JavaRandom::new(10842);
    let mut out = Vec::with_capacity(STAR_COUNT * 4);
    let mut placed = 0;
    while placed < STAR_COUNT {
        let x = rng.next_float() * 2.0 - 1.0;
        let y = rng.next_float() * 2.0 - 1.0;
        let z = rng.next_float() * 2.0 - 1.0;
        let size = 0.15 + rng.next_float() * 0.1;
        let length_sq = x * x + y * y + z * z;
        if !(0.010_000_001..=1.0).contains(&length_sq) {
            continue;
        }
        let center = Vec3::new(x, y, z).normalize() * 100.0;
        let z_rot = rng.next_float() * TAU;
        let toward = rotate_towards(-center, Vec3::Y);
        let rotation = Mat3::rot_z(-z_rot) * toward;
        let corners = [
            Vec3::new(size, -size, 0.0),
            Vec3::new(size, size, 0.0),
            Vec3::new(-size, size, 0.0),
            Vec3::new(-size, -size, 0.0),
        ];
        let mut quad = Vec::with_capacity(4);
        geometry::push_quad(
            &mut quad,
            [
                ((rotation * corners[0] + center).into(), [0.0, 0.0]),
                ((rotation * corners[1] + center).into(), [1.0, 0.0]),
                ((rotation * corners[2] + center).into(), [1.0, 1.0]),
                ((rotation * corners[3] + center).into(), [0.0, 1.0]),
            ],
            [1.0, 1.0, 1.0],
            false,
        );
        out.extend(quad);
        placed += 1;
    }
    out
}

/// JOML `Matrix3f.rotateTowards(dir, up)`.
fn rotate_towards(dir: Vec3, up: Vec3) -> Mat3 {
    let z = dir.normalize_or_zero();
    let x = up.cross(z).normalize_or_zero();
    let y = z.cross(x);
    Mat3::from_cols(x, y, z)
}

/// Vanilla 26.4 `SkyRenderer.extractRenderState`'s sky occluder angles,
/// in degrees above the horizon: its alpha runs from 0 at the first to 1
/// at the second. Below the world's floor (`isBelowMinY`) it covers all
/// but the sky straight above, under water (`FogType.WATER`) most of it,
/// else what lies below the horizon.
#[must_use]
pub const fn occluder_angles(below_min_y: bool, underwater: bool) -> (f32, f32) {
    if below_min_y {
        (15.0, 10.0)
    } else if underwater {
        (40.0, 20.0)
    } else {
        (-1.0, -8.0)
    }
}

/// The sky occluder's alpha where the eye looks `angle` degrees above the
/// horizon (`sky_occluder.fsh`'s `smoothstep(start, end, angle)`, its edges
/// reversed, as the drivers compute it).
#[must_use]
pub fn occluder_alpha((start, end): (f32, f32), angle: f32) -> f32 {
    let t = ((angle - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The occluder hides the sky below the horizon, fading in over the
    /// angles vanilla picks, and more of it below the floor and under water.
    #[test]
    fn the_occluder_fades_in_below_its_angles() {
        let normal = occluder_angles(false, false);
        assert_eq!(normal, (-1.0, -8.0));
        assert_eq!(occluder_angles(false, true), (40.0, 20.0));
        assert_eq!(occluder_angles(true, true), (15.0, 10.0));
        assert_eq!(occluder_alpha(normal, 0.0), 0.0);
        assert_eq!(occluder_alpha(normal, -1.0), 0.0);
        assert!((occluder_alpha(normal, -4.5) - 0.5).abs() < 1e-6);
        assert_eq!(occluder_alpha(normal, -8.0), 1.0);
        assert_eq!(occluder_alpha(normal, -90.0), 1.0);
        let water = occluder_angles(false, true);
        assert_eq!(occluder_alpha(water, 45.0), 0.0);
        assert!(occluder_alpha(water, 30.0) > 0.0 && occluder_alpha(water, 30.0) < 1.0);
        assert_eq!(occluder_alpha(water, 0.0), 1.0);
        let mut last = 0.0;
        for step in 0..=100u8 {
            let alpha = occluder_alpha(normal, -f32::from(step) / 10.0);
            assert!(alpha >= last, "the alpha only grows as the eye looks down");
            last = alpha;
        }
    }

    /// The horizon meets the disc's rim as the eye sees it and reaches
    /// below it, every quad drawn both ways round.
    #[test]
    fn the_horizon_closes_the_sky_below_the_disc() {
        let band = horizon(64.0);
        assert_eq!(band.len() % 8, 0);
        let highest = band.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        let rim = 16.0 / SKY_DISC_RADIUS;
        assert!((highest / 64.0 - rim).abs() < 1e-6);
        assert!(band.iter().all(|v| v.pos[1] >= -64.0));
        assert!(band.iter().any(|v| crate::same(v.pos, [0.0, -64.0, 0.0])));
    }
    use crate::clock::Environment;

    #[test]
    fn sun_at_noon_is_above() {
        let model = sun_model(&Environment::at(6000.0));
        let pos = model.transform_point3(Vec3::ZERO);
        assert!(
            pos.y > 90.0 && pos.x.abs() < 5.0 && pos.z.abs() < 5.0,
            "noon sun at {pos}"
        );
    }

    #[test]
    fn the_disc_reaches_five_hundred_blocks_round_and_the_dark_one_lies_below() {
        let top = sky_disc(16.0);
        assert_eq!(top.len(), 32);
        assert!(top.iter().all(|v| crate::same(v.pos[1], 16.0)));
        let far = top
            .iter()
            .map(|v| (v.pos[0] * v.pos[0] + v.pos[2] * v.pos[2]).sqrt())
            .fold(0.0, f32::max);
        assert!((far - 512.0).abs() < 1e-3);
        let bottom = sky_disc(-16.0);
        assert!(bottom.iter().all(|v| crate::same(v.pos[1], -16.0)));
        assert!((bottom[1].pos[0] - 512.0).abs() < 1e-3);
        assert!((top[1].pos[0] + 512.0).abs() < 1e-3);
    }

    #[test]
    fn the_sunrise_fan_fades_to_nothing_at_its_rim() {
        let fan = sunrise_fan();
        assert_eq!(fan.len(), 64);
        assert_eq!(fan[0].color[3], 255);
        assert_eq!(fan[1].color[3], 0);
        assert!((fan[1].pos[1] - 120.0).abs() < 1e-4);
        let at_dusk = sunrise_model(1.5, 1.0);
        let flat = sunrise_model(1.5, 0.0);
        let tip = Vec3::new(0.0, 120.0, -40.0);
        assert_ne!(at_dusk.transform_vector3(tip), flat.transform_vector3(tip));
    }

    #[test]
    fn the_end_sky_is_six_faces_of_tiles() {
        let sky = end_sky_box();
        assert_eq!(sky.len(), 6 * 16 * 16 * 4);
        assert!(sky.iter().all(|v| v.color[..3] == [40, 40, 40]));
        let reach = sky
            .iter()
            .flat_map(|v| v.pos)
            .map(f32::abs)
            .fold(0.0, f32::max);
        assert!((reach - 100.0).abs() < 1e-3);
    }

    #[test]
    fn stars_fill_the_sky() {
        let stars = star_quads();
        assert_eq!(stars.len(), STAR_COUNT * 4);
    }
}
