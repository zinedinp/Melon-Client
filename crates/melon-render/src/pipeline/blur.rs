//! The menu background blur.

use majestix_vk::Spirv;

use super::{Formats, Pass, PipelineDesc};
use melon_base::gfx::texture;

pub(crate) static VERT_SPV: Spirv = melon_base::built_shader!("blur.vert");
pub(crate) static FRAG_SPV: Spirv = melon_base::built_shader!("blur.frag");

/// `vec2 texel_step`, `float radius`, padded to a `vec4`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 16;

/// The blur pipeline, for every target of `formats`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create(device: &majestix_vk::Device, formats: Formats) -> anyhow::Result<Pass> {
    let desc = PipelineDesc {
        push: PUSH_CONSTANT_SIZE,
        ..PipelineDesc::new(&VERT_SPV, &FRAG_SPV, &[&texture::LAYOUT])
    };
    Pass::new(device, formats, &desc)
}
