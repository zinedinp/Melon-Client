//! Vanilla entity blob shadows (`EntityRenderer.extractShadow`).

use glam::Vec3;
use pumpkin_data::BlockStateId;

use crate::geometry;
use crate::level::Level;
use crate::lightmap;
use crate::mesh::WorldVertex;
use crate::physics::block_at;
use miraculix::cast::Cast;

/// `AvatarRenderer` / `LivingEntityRenderer` player shadow.
pub const PLAYER_RADIUS: f32 = 0.5;
/// `EntityRenderer.MAX_SHADOW_RADIUS`.
const MAX_RADIUS: f32 = 32.0;
/// `EntityRenderer`: `1 - distSq / 256`.
const DIST_FALLOFF: f32 = 256.0;
/// `SHADOW_POWER_FALLOFF_Y`.
const HEIGHT_FALLOFF: f32 = 0.5;
/// Raised off the block top so the depth test does not fight the terrain.
const Y_BIAS: f32 = 0.001;

/// What the shadow's light reads of the world: `Level.getSkyDarken` (as
/// the sky light level it leaves) and the dimension's `ambientLight`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowLight {
    pub sky_light_level: f32,
    pub ambient: f32,
}

impl ShadowLight {
    /// Full daylight in the overworld.
    #[cfg(test)]
    pub(crate) const DAY: Self = Self {
        sky_light_level: 15.0,
        ambient: 0.0,
    };

    /// `Level.getMaxLocalRawBrightness`: block light, or the sky's less
    /// the darkening of the time of day.
    fn raw_brightness(self, block: u8, sky: u8) -> u8 {
        let darken = (15.0 - self.sky_light_level)
            .round()
            .clamp(0.0, 15.0)
            .saturating_as::<i32>();
        block.max((i32::from(sky) - darken).clamp(0, 15).wrapping_as::<u8>())
    }

    /// `Lightmap.getBrightness(dimensionType, level)`.
    fn brightness(self, level: u8) -> f32 {
        let curved = lightmap::get_brightness(level);
        curved + (1.0 - curved) * self.ambient
    }
}

/// Shadow quads under `feet` as seen from `camera`, vanilla's piece walk
/// (`EntityRenderer.extractShadow`): `strength` is `getShadowStrength`.
#[must_use]
pub fn quads(
    level: &Level,
    feet: Vec3,
    camera: Vec3,
    radius: f32,
    strength: f32,
    light: ShadowLight,
) -> Vec<WorldVertex> {
    let radius = radius.min(MAX_RADIUS);
    if radius <= 0.0 {
        return Vec::new();
    }
    let dist_sq = feet.distance_squared(camera);
    let pow = (1.0 - dist_sq / DIST_FALLOFF) * strength;
    if pow <= 0.0 {
        return Vec::new();
    }
    let depth = (pow / HEIGHT_FALLOFF - 1.0).min(radius);
    let x0 = (feet.x - radius).floor().saturating_as::<i32>();
    let x1 = (feet.x + radius).floor().saturating_as::<i32>();
    let z0 = (feet.z - radius).floor().saturating_as::<i32>();
    let z1 = (feet.z + radius).floor().saturating_as::<i32>();
    let y0 = (feet.y - depth).floor().saturating_as::<i32>();
    let y1 = feet.y.floor().saturating_as::<i32>();

    let mut out = Vec::new();
    for z in z0..=z1 {
        for x in x0..=x1 {
            for y in y0..=y1 {
                piece(&mut out, level, feet, pow, radius, light, [x, y, z]);
            }
        }
    }
    out
}

fn piece(
    out: &mut Vec<WorldVertex>,
    level: &Level,
    feet: Vec3,
    pow: f32,
    radius: f32,
    shadow_light: ShadowLight,
    [x, y, z]: [i32; 3],
) {
    let below = BlockStateId::new(block_at(level, x, y - 1, z));
    let Some(state) = below.filter(|id| id.as_u16() != 0) else {
        return;
    };
    // `getRenderShape() != INVISIBLE`: a barrier is full but not drawn.
    if !state.to_state().is_full_cube() || state.to_block_id() == pumpkin_data::Block::BARRIER.id {
        return;
    }
    let (block, sky) = level.light_at(x, y, z);
    let brightness = shadow_light.raw_brightness(block, sky);
    if brightness <= 3 {
        return;
    }
    let light = shadow_light.brightness(brightness);
    let power_at_depth = pow - (feet.y - y.nearest_as::<f32>()) * HEIGHT_FALLOFF;
    let alpha = (power_at_depth * 0.5 * light).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return;
    }
    let y_top = y.nearest_as::<f32>() + Y_BIAS;
    let x0 = x.nearest_as::<f32>();
    let x1 = x0 + 1.0;
    let z0 = z.nearest_as::<f32>();
    let z1 = z0 + 1.0;
    let u_at = |world_x: f32| -(world_x - feet.x) / 2.0 / radius + 0.5;
    let v_at = |world_z: f32| -(world_z - feet.z) / 2.0 / radius + 0.5;
    // Vanilla's corner order, an upward face: the pipeline culls back faces.
    geometry::push_quad(
        out,
        [
            ([x0, y_top, z0], [u_at(x0), v_at(z0)]),
            ([x0, y_top, z1], [u_at(x0), v_at(z1)]),
            ([x1, y_top, z1], [u_at(x1), v_at(z1)]),
            ([x1, y_top, z0], [u_at(x1), v_at(z0)]),
        ],
        [1.0; 3],
        false,
    );
    let start = out.len().saturating_sub(4);
    for vertex in &mut out[start..] {
        vertex.color[3] = (alpha * 255.0).round().saturating_as::<u8>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, ChunkLight, Section};

    fn flat_world(sky: u8) -> Level {
        let mut level = Level::default();
        let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
        for section in &mut sections[..8] {
            *section = Section::filled(1);
        }
        level.insert(Chunk::new(0, 0, sections).with_light(ChunkLight::filled_sky(sky)));
        level
    }

    #[test]
    fn standing_player_casts_a_shadow() {
        let level = flat_world(15);
        let feet = Vec3::new(8.0, 64.0, 8.0);
        let camera = feet + Vec3::new(0.0, 1.62, 4.0);
        let verts = quads(&level, feet, camera, PLAYER_RADIUS, 1.0, ShadowLight::DAY);
        assert!(!verts.is_empty(), "expected shadow quads on the floor");
        assert!(verts.len().is_multiple_of(4));
    }

    #[test]
    fn shadow_quads_face_up() {
        let level = flat_world(15);
        let feet = Vec3::new(8.3, 64.0, 8.6);
        let camera = feet + Vec3::new(0.0, 1.62, 4.0);
        let verts = quads(&level, feet, camera, 1.5, 1.0, ShadowLight::DAY);
        assert_ne!(verts, [] as [crate::mesh::WorldVertex; 0]);
        for quad in verts.chunks(4) {
            let [a, b, c] = [0, 1, 2].map(|i| Vec3::from_array(quad[i].pos));
            // Wound as the other upward faces (a fluid's top), which the
            // back-face culling keeps.
            assert!((b - a).cross(c - a).y > 0.0, "a shadow quad faces down");
        }
    }

    #[test]
    fn night_dims_the_sky_light_a_shadow_reads() {
        let level = flat_world(15);
        let feet = Vec3::new(8.0, 64.0, 8.0);
        let camera = feet + Vec3::new(0.0, 1.62, 4.0);
        let alpha = |light| quads(&level, feet, camera, PLAYER_RADIUS, 1.0, light)[0].color[3];
        let night = ShadowLight {
            sky_light_level: 4.0,
            ambient: 0.0,
        };
        assert!(alpha(night) < alpha(ShadowLight::DAY));
    }

    #[test]
    fn a_weaker_shadow_is_fainter() {
        let level = flat_world(15);
        let feet = Vec3::new(8.0, 64.0, 8.0);
        let camera = feet + Vec3::new(0.0, 1.62, 4.0);
        let full = quads(&level, feet, camera, 0.15, 1.0, ShadowLight::DAY);
        let item = quads(&level, feet, camera, 0.15, 0.75, ShadowLight::DAY);
        assert!(item[0].color[3] < full[0].color[3]);
    }

    #[test]
    fn unlit_ground_casts_no_shadow() {
        let level = flat_world(0);
        let feet = Vec3::new(8.0, 64.0, 8.0);
        let verts = quads(
            &level,
            feet,
            feet + Vec3::Z * 4.0,
            PLAYER_RADIUS,
            1.0,
            ShadowLight::DAY,
        );
        assert_eq!(verts, [] as [crate::mesh::WorldVertex; 0]);
    }
}
