//! 3D pass: world skybox as a cubemap cube around the camera, and the sky
//! occluder.

use majestix_core::backend::Backend;
use majestix_core::desc::{Blend, Compare, DepthTest, Format};

use super::Formats;
use crate::shaders::{Code, Shader};
use melon_base::gfx::pipeline::PipelineDesc;
use melon_base::gfx::texture;
use miraculix::cast::Cast;

/// `mat4 view_proj`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 64;

/// Vanilla `CubeMap.PROJECTION_FOV` / `PROJECTION_Z_NEAR` / `PROJECTION_Z_FAR`.
pub(crate) const Z_NEAR: f32 = 0.05;
pub(crate) const Z_FAR: f32 = 10.0;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Vertex {
    pub pos: [f32; 3],
}

const _: () = assert!(std::mem::size_of::<Vertex>() == 12);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl numerobis::elem::Pod for Vertex {}

/// Vanilla `CubeMap.initializeVertices()`: six quads as a triangle list.
pub(crate) const CUBE_VERTICES: [Vertex; 36] = {
    const fn v(x: f32, y: f32, z: f32) -> Vertex {
        Vertex { pos: [x, y, z] }
    }
    [
        v(-1.0, -1.0, 1.0),
        v(-1.0, 1.0, 1.0),
        v(1.0, 1.0, 1.0),
        v(-1.0, -1.0, 1.0),
        v(1.0, 1.0, 1.0),
        v(1.0, -1.0, 1.0),
        v(1.0, -1.0, 1.0),
        v(1.0, 1.0, 1.0),
        v(1.0, 1.0, -1.0),
        v(1.0, -1.0, 1.0),
        v(1.0, 1.0, -1.0),
        v(1.0, -1.0, -1.0),
        v(1.0, -1.0, -1.0),
        v(1.0, 1.0, -1.0),
        v(-1.0, 1.0, -1.0),
        v(1.0, -1.0, -1.0),
        v(-1.0, 1.0, -1.0),
        v(-1.0, -1.0, -1.0),
        v(-1.0, -1.0, -1.0),
        v(-1.0, 1.0, -1.0),
        v(-1.0, 1.0, 1.0),
        v(-1.0, -1.0, -1.0),
        v(-1.0, 1.0, 1.0),
        v(-1.0, -1.0, 1.0),
        v(-1.0, -1.0, -1.0),
        v(-1.0, -1.0, 1.0),
        v(1.0, -1.0, 1.0),
        v(-1.0, -1.0, -1.0),
        v(1.0, -1.0, 1.0),
        v(1.0, -1.0, -1.0),
        v(-1.0, 1.0, 1.0),
        v(-1.0, 1.0, -1.0),
        v(1.0, 1.0, -1.0),
        v(-1.0, 1.0, 1.0),
        v(1.0, 1.0, -1.0),
        v(1.0, 1.0, 1.0),
    ]
};

/// The sky pipeline, for every target of `formats`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create<B: Backend>(
    device: &B::Device,
    formats: Formats,
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    let (vert, frag) = (code(device, Shader::SkyVert), code(device, Shader::SkyFrag));
    let desc = PipelineDesc::<B> {
        push: PUSH_CONSTANT_SIZE,
        vertex_stride: (std::mem::size_of::<Vertex>()).wrapping_as::<u32>(),
        attributes: &[(Format::Rgb32Sfloat, 0)],
        ..PipelineDesc::new(vert, frag, &[&texture::LAYOUT])
    };
    desc.create(device, formats)
}

/// The sky occluder's push constants (`sky_occluder.glsl`): the inverse
/// view-projection, the colour and the angles.
pub(crate) const OCCLUDER_PUSH_SIZE: u32 = 96;

/// The sky occluder's push constants: the inverse of `view_proj` (the sky's
/// projection and rotation), the fog's `color`, and the angles in degrees
/// the smoothstep runs from and to.
pub(crate) fn occluder_push(
    view_proj: glam::Mat4,
    color: [f32; 3],
    (start, end): (f32, f32),
) -> [f32; 24] {
    let mut push = [0.0; 24];
    push[..16].copy_from_slice(&view_proj.inverse().to_cols_array());
    push[16..19].copy_from_slice(&color);
    push[19] = 1.0;
    push[20] = start;
    push[21] = end;
    push
}

/// The sky occluder's pipeline (`SkyElement.SKY_OCCLUDER`: a full-screen
/// triangle, `BlendFunction.TRANSLUCENT`), for every target of `formats`:
/// at the cleared depth the viewport pins the sky to, tested, not written,
/// as the sky's other parts.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create_occluder<B: Backend>(
    device: &B::Device,
    formats: Formats,
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    let (vert, frag) = (
        code(device, Shader::SkyOccluderVert),
        code(device, Shader::SkyOccluderFrag),
    );
    let desc = PipelineDesc::<B> {
        push: OCCLUDER_PUSH_SIZE,
        depth: Some(DepthTest {
            compare: Compare::GreaterOrEqual,
            write: false,
        }),
        blend: Some(Blend::ALPHA),
        ..PipelineDesc::new(vert, frag, &[])
    };
    desc.create(device, formats)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shader's unprojection at two depths finds the direction a pixel
    /// looks in: straight ahead at the centre, up at the top (Vulkan's clip
    /// y points down).
    #[test]
    fn the_occluder_unprojects_to_the_view_direction() {
        let projection = melon_world::projection::world_projection(70.0, 1.0, 256.0);
        let push = occluder_push(projection, [0.5; 3], (-1.0, -8.0));
        let inverse = glam::Mat4::from_cols_slice(&push[..16]);
        let direction = |x: f32, y: f32| {
            let point = |z: f32| {
                let p = inverse * glam::Vec4::new(x, y, z, 1.0);
                p.truncate() / p.w
            };
            (point(0.0) - point(1.0)).normalize()
        };
        assert!(direction(0.0, 0.0).abs_diff_eq(glam::Vec3::NEG_Z, 1e-4));
        assert!(direction(0.0, -1.0).y > 0.5);
        assert!(direction(0.0, 1.0).y < -0.5);
        assert_eq!(&push[16..22], &[0.5, 0.5, 0.5, 1.0, -1.0, -8.0]);
    }
}
