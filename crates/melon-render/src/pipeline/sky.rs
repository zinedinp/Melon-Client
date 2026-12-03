//! 3D pass: world skybox as a cubemap cube around the camera.

use majestix_core::desc::Format;
use majestix_vk::Spirv;

use super::{Formats, PipelineDesc};
use melon_base::gfx::texture;
use miraculix::cast::Cast;

static VERT_SPV: Spirv = melon_base::built_shader!("sky.vert");
static FRAG_SPV: Spirv = melon_base::built_shader!("sky.frag");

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
pub(crate) fn create(device: &majestix_vk::Device, formats: Formats) -> anyhow::Result<majestix_vk::Pipeline> {
    let desc = PipelineDesc {
        push: PUSH_CONSTANT_SIZE,
        vertex_stride: (std::mem::size_of::<Vertex>()).wrapping_as::<u32>(),
        attributes: &[(Format::Rgb32Sfloat, 0)],
        ..PipelineDesc::new(&VERT_SPV, &FRAG_SPV, &[&texture::LAYOUT])
    };
    desc.create(device, formats)
}
