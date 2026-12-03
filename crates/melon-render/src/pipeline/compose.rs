//! An image over the whole frame, in the scene's pass: a shader pack's
//! last image, turned upright (GL's images lie bottom row first), or the
//! frame kept while a pack loads. The blur's full-screen triangle.

use majestix_vk::Spirv;

use super::{Formats, PipelineDesc};
use melon_base::gfx::texture;

pub(crate) static FRAG_SPV: Spirv = melon_base::built_shader!("pack_compose.frag");

/// `float flip`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 4;

/// The compose pipeline, for every target of `formats`;
/// it samples through the texture set.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create(device: &majestix_vk::Device, formats: Formats) -> anyhow::Result<majestix_vk::Pipeline> {
    let desc = PipelineDesc {
        push: PUSH_CONSTANT_SIZE,
        ..PipelineDesc::new(&super::blur::VERT_SPV, &FRAG_SPV, &[&texture::LAYOUT])
    };
    desc.create(device, formats)
}
