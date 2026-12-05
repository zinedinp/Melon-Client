//! An image over the whole frame, in the scene's pass: a shader pack's
//! last image, turned upright (GL's images lie bottom row first), or the
//! frame kept while a pack loads. The blur's full-screen triangle.

use majestix_core::backend::Backend;

use super::Formats;
use crate::shaders::{Code, Shader};
use melon_base::gfx::pipeline::PipelineDesc;
use melon_base::gfx::texture;

/// `float flip`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 4;

/// The compose pipeline, for every target of `formats`;
/// it samples through the texture set.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create<B: Backend>(
    device: &B::Device,
    formats: Formats,
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    let (vert, frag) = (
        code(device, Shader::BlurVert),
        code(device, Shader::PackComposeFrag),
    );
    let desc = PipelineDesc::<B> {
        push: PUSH_CONSTANT_SIZE,
        ..PipelineDesc::new(vert, frag, &[&texture::LAYOUT])
    };
    desc.create(device, formats)
}
