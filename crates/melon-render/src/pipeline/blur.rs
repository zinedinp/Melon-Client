//! The menu background blur.

use majestix_core::backend::Backend;
use majestix_vk::Spirv;
use melon_base::gfx::pipeline::PipelineDesc;
use melon_base::gfx::texture;

use super::Formats;

pub(crate) static VERT_SPV: Spirv = melon_base::built_shader!("blur.vert");
pub(crate) static FRAG_SPV: Spirv = melon_base::built_shader!("blur.frag");

/// `vec2 texel_step`, `float radius`, padded to a `vec4`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 16;

/// The blur pipeline of `blur.vert` and `blur.frag`, for every target of
/// `formats`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create<B: Backend>(
    device: &B::Device,
    formats: Formats,
    (vert, frag): (&B::ShaderCode, &B::ShaderCode),
) -> anyhow::Result<B::Pipeline> {
    let desc = PipelineDesc::<B> {
        push: PUSH_CONSTANT_SIZE,
        ..PipelineDesc::new(vert, frag, &[&texture::LAYOUT])
    };
    desc.create(device, formats)
}
