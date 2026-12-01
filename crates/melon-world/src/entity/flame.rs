//! `FlameFeatureRenderer`: the fire on a burning entity
//! (`Entity.displayFireAnimation`). Quads of `block/fire_0` and `fire_1`
//! stacked up its height, each 0.45 higher, a tenth narrower and 0.03
//! further back than the last, turned about y to the camera; at block
//! light 15, cut out (`entityCutoutCull` on the block atlas).

use glam::{Mat4, Quat, Vec3};

use crate::geometry;
use crate::mesh::WorldVertex;

/// The sprites, in the block atlas.
pub const SPRITES: [&str; 2] = ["minecraft:block/fire_0", "minecraft:block/fire_1"];

/// How many quads the fire of an entity `width` × `height` has: one per
/// 0.45 of its height in units of `width * 1.4`.
#[must_use]
pub fn layers((width, height): (f32, f32)) -> usize {
    let scale = width * 1.4;
    if scale <= 0.0 {
        return 0;
    }
    let mut h = height / scale;
    let mut count = 0;
    while h > 0.0 {
        h -= 0.45;
        count += 1;
    }
    count
}

/// The fire's `layers` quads, in units of the entity's width × 1.4;
/// `sprites` are `fire_0`'s and `fire_1`'s atlas rects (`u0 v0 u1 v1`).
/// Each quad both ways round: vanilla culls the back, which never faces
/// the camera, so drawing it too looks the same and leaves the winding
/// to no pipeline.
#[must_use]
pub fn vertices(layers: usize, sprites: [[f32; 4]; 2]) -> Vec<WorldVertex> {
    // `setNormal(pose, 0, 1, 0)`: lit from above.
    let shade = geometry::shade(Vec3::Y);
    let color = [shade; 3];
    let mut out = Vec::with_capacity(layers * 8);
    let (mut r, mut y, mut z) = (0.5f32, 0.0f32, 0.0f32);
    for ss in 0..layers {
        let [u0, v0, u1, v1] = sprites[ss % 2];
        let (u0, u1) = if ss / 2 % 2 == 0 { (u1, u0) } else { (u0, u1) };
        let quad = [
            WorldVertex::new([-r, y, z], [u1, v1], color),
            WorldVertex::new([r, y, z], [u0, v1], color),
            WorldVertex::new([r, 1.4 + y, z], [u0, v0], color),
            WorldVertex::new([-r, 1.4 + y, z], [u1, v0], color),
        ];
        out.extend(quad);
        out.extend(quad.into_iter().rev());
        y += 0.45;
        r *= 0.9;
        z -= 0.03;
    }
    geometry::mark_shade(&mut out, shade);
    out
}

/// Where the fire's quads go, from the entity's feet: scaled to its width
/// × 1.4, turned about y as the camera is (`camera_yaw`, `Camera.yRot`),
/// moved forward by less the taller it is.
#[must_use]
pub fn model((width, height): (f32, f32), camera_yaw: f32) -> Mat4 {
    let scale = width * 1.4;
    let h = if scale > 0.0 { height / scale } else { 0.0 };
    // `Mth.rotationAroundAxis(Y_AXIS, camera.orientation)`.
    let turn = Quat::from_rotation_y((180.0 - camera_yaw).to_radians());
    Mat4::from_scale(Vec3::splat(scale))
        * Mat4::from_quat(turn)
        * Mat4::from_translation(Vec3::new(0.0, 0.0, 0.3 - h.trunc() * 0.02))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zombie (0.6 × 1.95): 1.95 / 0.84 = 2.32, so six quads.
    #[test]
    fn a_zombie_burns_in_six_layers() {
        assert_eq!(layers((0.6, 1.95)), 6);
        assert_eq!(layers((0.0, 1.0)), 0);
    }

    /// The quads alternate the sprites, mirror every other pair, and climb
    /// and narrow.
    #[test]
    fn the_layers_climb_narrow_and_alternate() {
        let a = [0.0, 0.0, 0.5, 0.5];
        let b = [0.5, 0.5, 1.0, 1.0];
        let v = vertices(3, [a, b]);
        assert_eq!(v.len(), 24, "both sides");
        assert_eq!(v[7].pos, v[0].pos, "the back runs the other way");
        // The first pair swaps u (its left corner takes the sprite's u0),
        // the next pair doesn't.
        assert_eq!(v[0].uv, [0.0, 0.5]);
        assert_eq!(v[0].pos, [-0.5, 0.0, 0.0]);
        assert_eq!(v[8].uv, [0.5, 1.0], "fire_1");
        assert!((v[8].pos[1] - 0.45).abs() < 1e-6);
        assert!((v[8].pos[0] + 0.45).abs() < 1e-6);
        assert_eq!(v[16].uv, [0.5, 0.5], "fire_0, not swapped");
        assert!((v[16].pos[2] + 0.06).abs() < 1e-6);
    }

    /// The quads face the camera: looking along `camera_yaw`, their front
    /// (+z) points back at it.
    #[test]
    fn the_fire_faces_the_camera() {
        for yaw in [0.0f32, 90.0, -135.0, 180.0] {
            let m = model((0.6, 1.8), yaw);
            let front = m.transform_vector3(Vec3::Z).normalize();
            // `Camera.yRot`'s look: -sin(yaw) along x, cos(yaw) along z.
            let rad = yaw.to_radians();
            let look = Vec3::new(-rad.sin(), 0.0, rad.cos());
            assert!(front.dot(look) < -0.99, "{yaw}: {front} vs {look}");
        }
    }
}
