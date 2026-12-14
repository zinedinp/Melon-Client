//! The shadow pass's camera, from the format's documentation: it looks
//! along the sun's (by night the moon's) light, 100 blocks toward it from
//! the player, its place snapped to `shadowIntervalSize`; orthographic
//! over `shadowDistance` each way, or a perspective of `shadowMapFov`.
//!
//! `shadowModelView` takes player space (the world relative to the eye),
//! as `gbufferModelViewInverse` gives it; its rotation turns the light's
//! direction to `+z`, so `shadowLightPosition` and the shadow map agree.
//!
//! The maps ([`ShadowMaps`]): `shadowtex0` with all of it, `shadowtex1`
//! copied before the translucent draws, and the shadowcolor buffers, one
//! image each (no `shadowcomp` flips them yet).

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use glam::camera::rh::proj::opengl;
use glam::{DVec3, Mat4, Vec3};
use majestix_core::backend::Backend;
use majestix_core::desc::{Extent, Format};
use melon_shaderpack::optifine::directives::Settings;

use super::targets::{BufferFormat, Depth, Half, make_half, retire_half};

/// How far toward the light the camera stands, in blocks.
const DISTANCE: f32 = 100.0;
/// The shadow map's side, at most.
const MAX_SIDE: u32 = 8192;

/// The shadow pass's images, `shadowMapResolution` square.
pub(crate) struct ShadowMaps<B: Backend> {
    pub extent: Extent,
    /// `shadowtex0` (drawn into), `shadowtex1`.
    pub depths: [Depth<B>; 2],
    /// By buffer, the shadowcolor ones the pack uses.
    pub colors: Vec<Option<(BufferFormat, Half<B>)>>,
}

impl<B: Backend> ShadowMaps<B> {
    pub(crate) fn new(
        device: &B::Device,
        side: u32,
        depth_format: Format,
        formats: &[Option<BufferFormat>],
    ) -> anyhow::Result<Self> {
        let side = side.clamp(16, MAX_SIDE);
        let extent = Extent::new(side, side);
        let first = Depth::new(device, depth_format, extent)?;
        let second = match Depth::new(device, depth_format, extent) {
            Ok(d) => d,
            Err(e) => {
                first.retire(device);
                return Err(e);
            }
        };
        let mut made = Self {
            extent,
            depths: [first, second],
            colors: Vec::new(),
        };
        for format in formats {
            let color = match format {
                Some(format) => match make_half(device, format, extent) {
                    Ok(half) => Some((*format, half)),
                    Err(e) => {
                        made.retire(device);
                        return Err(e);
                    }
                },
                None => None,
            };
            made.colors.push(color);
        }
        Ok(made)
    }

    /// Buffer `n`'s image, if made.
    pub(crate) fn color(&self, n: u32) -> Option<&(BufferFormat, Half<B>)> {
        self.colors.get(n as usize)?.as_ref()
    }

    pub(crate) fn retire(self, device: &B::Device) {
        for depth in self.depths {
            depth.retire(device);
        }
        for (_, half) in self.colors.into_iter().flatten() {
            retire_half(device, &half);
        }
    }
}

/// The sky's turn for a body at `angle` (`SkyRenderer`: y by -90°, the
/// path's tilt about z, then the angle about x); its up is the body.
pub(crate) fn sky(angle: f32, sun_path_rotation: f32) -> Mat4 {
    Mat4::from_rotation_y(-FRAC_PI_2)
        * Mat4::from_rotation_z(sun_path_rotation.to_radians())
        * Mat4::from_rotation_x(angle)
}

/// How far from the eye the shadow pass draws, each way: Iris's box,
/// `shadowDistance` times `shadowDistanceRenderMul`; `None` (a negative or
/// zero product) leaves it to the render distance.
pub(crate) fn reach(settings: &Settings) -> Option<f32> {
    let reach = settings.shadow_distance * settings.shadow_distance_render_mul;
    (settings.shadow_distance_render_mul >= 0.0 && reach > 0.0).then_some(reach)
}

/// The shadow pass's culling with `shadow.culling=reversed` (Iris's
/// `ReversedAdvancedShadowCullingFrustum`): the reach and the cube kept
/// whole (`voxelDistance`). The reach is `shadowDistance` at least once
/// (an unset multiplier counts as 1) and not capped by the render
/// distance.
pub(crate) fn reversed(settings: &Settings) -> (Option<f32>, Option<f32>) {
    let mul = if settings.shadow_distance_render_mul < 0.0 {
        1.0
    } else {
        settings.shadow_distance_render_mul
    };
    let keep = (settings.voxel_distance > 0.0).then_some(settings.voxel_distance * mul);
    (Some((settings.shadow_distance * mul).max(0.0)), keep)
}

/// The shadow camera of a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShadowCamera {
    pub model_view: Mat4,
    /// GL's (depth `-1..1`).
    pub projection: Mat4,
}

impl ShadowCamera {
    /// For an eye at `eye` and the sun at `sun_angle` (radians, 0 at noon).
    pub(crate) fn new(settings: &Settings, eye: DVec3, sun_angle: f32) -> Self {
        // The format's `sunAngle`: 0 at sunrise, below 0.5 by day.
        let day = (sun_angle / TAU + 0.25).rem_euclid(1.0) < 0.5;
        let light = if day { sun_angle } else { sun_angle + PI };
        let rotation =
            Mat4::from_rotation_x(FRAC_PI_2) * sky(light, settings.sun_path_rotation).transpose();
        let interval = f64::from(settings.shadow_interval_size);
        let snap = if interval > 0.0 {
            let half = interval / 2.0;
            DVec3::new(
                eye.x.rem_euclid(interval) - half,
                eye.y.rem_euclid(interval) - half,
                eye.z.rem_euclid(interval) - half,
            )
            .as_vec3()
        } else {
            Vec3::ZERO
        };
        let model_view = Mat4::from_translation(Vec3::new(0.0, 0.0, -DISTANCE))
            * rotation
            * Mat4::from_translation(snap);
        let (near, far) = (settings.shadow_near_plane, settings.shadow_far_plane);
        let projection = if let Some(fov) = settings.shadow_map_fov {
            opengl::perspective(fov.to_radians(), 1.0, near, far)
        } else {
            let d = settings.shadow_distance;
            opengl::orthographic(-d, d, -d, d, near, far)
        };
        Self {
            model_view,
            projection,
        }
    }

    /// Its view volume for culling: player space to Vulkan's clip space
    /// (depth `0..1`), as [`melon_world::culling::frustum::Frustum`] takes it.
    pub(crate) fn culling(&self) -> Mat4 {
        let depth = Mat4::from_cols_array(&[
            1.0, 0.0, 0.0, 0.0, //
            0.0, 1.0, 0.0, 0.0, //
            0.0, 0.0, 0.5, 0.0, //
            0.0, 0.0, 0.5, 1.0,
        ]);
        depth * self.projection * self.model_view
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;

    fn settings(sun_path_rotation: f32) -> Settings {
        let mut s = Settings::read(
            &melon_shaderpack::optifine::directives::Consts::default(),
            false,
        );
        s.sun_path_rotation = sun_path_rotation;
        s
    }

    /// The light's direction turns to `+z` (toward the camera), by day
    /// the sun's and by night the moon's, whatever the path's tilt.
    #[test]
    fn the_camera_looks_along_the_light() {
        for spr in [0.0, -40.0, 25.0] {
            for angle in [0.0, 0.7, -1.2, 2.5, PI, 4.0] {
                let camera = ShadowCamera::new(&settings(spr), DVec3::ZERO, angle);
                let day = (angle / TAU + 0.25).rem_euclid(1.0) < 0.5;
                let sun = (sky(angle, spr) * Vec4::Y).truncate();
                let light = if day { sun } else { -sun };
                let seen = camera.model_view.transform_vector3(light);
                assert!((seen - Vec3::Z).length() < 1e-4, "{spr} {angle}: {seen}");
            }
        }
    }

    /// At noon the light is straight up: the camera stands above the
    /// player and the player is in the middle of the map.
    #[test]
    fn at_noon_the_player_is_below_the_camera_in_the_middle() {
        let s = settings(0.0);
        let camera = ShadowCamera::new(&s, DVec3::new(0.5, 70.25, -3.0), 0.0);
        let eye = camera.model_view.transform_point3(Vec3::ZERO);
        assert!(eye.x.abs() <= 1.0 && eye.y.abs() <= 1.0, "{eye}");
        assert!((eye.z + DISTANCE).abs() <= 1.0, "{eye}");
        let above = camera
            .model_view
            .transform_point3(Vec3::new(0.0, 10.0, 0.0));
        assert!(above.z > eye.z, "nearer the camera");
        let clip = camera.projection * camera.model_view * Vec4::new(0.0, 0.0, 0.0, 1.0);
        assert!(clip.z.abs() < clip.w, "inside the depth range");
    }

    /// Moving within a snap cell moves nothing on the map: a world point
    /// keeps its place in shadow space.
    #[test]
    fn the_camera_snaps_to_the_interval() {
        let s = settings(0.0);
        let point = DVec3::new(10.0, 64.0, 10.0);
        let at = |eye: DVec3| {
            let camera = ShadowCamera::new(&s, eye, 0.3);
            camera.model_view.transform_point3((point - eye).as_vec3())
        };
        let a = at(DVec3::new(0.2, 70.1, 0.3));
        let b = at(DVec3::new(1.7, 71.9, 1.1));
        assert!((a - b).length() < 1e-3, "{a} {b}");
    }

    /// `shadowDistanceRenderMul` limits the pass when the pack sets it
    /// (`-1`, the default, doesn't).
    #[test]
    fn the_render_mul_sets_the_reach() {
        let mut s = settings(0.0);
        assert_eq!(reach(&s), None);
        s.shadow_distance = 120.0;
        s.shadow_distance_render_mul = 1.0;
        assert_eq!(reach(&s), Some(120.0));
        s.shadow_distance_render_mul = 0.5;
        assert_eq!(reach(&s), Some(60.0));
        s.shadow_distance_render_mul = 0.0;
        assert_eq!(reach(&s), None);
    }

    /// `shadow.culling=reversed`: the reach is `shadowDistance` times the
    /// multiplier (1 when unset), the kept cube `voxelDistance` times it.
    #[test]
    fn reversed_culling_keeps_the_voxel_cube() {
        let mut s = settings(0.0);
        s.shadow_distance = 120.0;
        assert_eq!(reversed(&s), (Some(120.0), None));
        s.voxel_distance = 32.0;
        assert_eq!(reversed(&s), (Some(120.0), Some(32.0)));
        s.shadow_distance_render_mul = 0.5;
        assert_eq!(reversed(&s), (Some(60.0), Some(16.0)));
    }

    /// The culling matrix keeps what the camera draws.
    #[test]
    fn culling_keeps_the_player() {
        let camera = ShadowCamera::new(&settings(0.0), DVec3::new(3.0, 80.0, 3.0), 0.4);
        let frustum =
            melon_world::culling::frustum::Frustum::from_view_projection(camera.culling());
        assert!(frustum.sees_box(Vec3::splat(-1.0), Vec3::splat(1.0)));
        assert!(!frustum.sees_box(Vec3::splat(500.0), Vec3::splat(501.0)));
    }
}
