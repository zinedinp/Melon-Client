//! The frame's own targets laid into the scene's pass, pixel for pixel,
//! over the inputs' set (`pass::inputs`): Improved Fog's sky behind the
//! terrain (vanilla `RenderPipelines.BLIT_SKY`) and the clouds at their
//! depth (`RenderPipelines.blitClouds`). The blur's full-screen triangle.

use majestix_core::backend::Backend;
use majestix_core::desc::{Blend, Compare, DepthTest};

use super::Formats;
use crate::shaders::{Code, Shader};
use melon_base::gfx::pipeline::PipelineDesc;

/// Which target a blit lays in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Blit {
    /// The sky: unblended, at the cleared depth the viewport pins it to,
    /// tested so only what nothing covers shows (`BLIT_SKY`'s
    /// `DepthStencilState.DEFAULT`; writing it changes nothing there).
    Sky,
    /// The clouds: blended over the scene (`BlendFunction.TRANSLUCENT`,
    /// their colour unpremultiplied), at their own depth, tested and
    /// written as vanilla's clouds are.
    Clouds,
}

/// The blit pipeline for `blit`, for every target of `formats`.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create<B: Backend>(
    device: &B::Device,
    formats: Formats,
    blit: Blit,
    code: Code<B>,
) -> anyhow::Result<B::Pipeline> {
    let (frag, write, blend) = match blit {
        Blit::Sky => (Shader::BlitSkyFrag, false, None),
        Blit::Clouds => (Shader::BlitCloudsFrag, true, Some(Blend::ALPHA)),
    };
    let (vert, frag) = (code(device, Shader::BlurVert), code(device, frag));
    let desc = PipelineDesc::<B> {
        depth: Some(DepthTest {
            compare: Compare::GreaterOrEqual,
            write,
        }),
        blend,
        ..PipelineDesc::new(vert, frag, &[&crate::pass::inputs::LAYOUT])
    };
    desc.create(device, formats)
}
