//! A pack's full-screen programs as pipelines: each draws a quad (six
//! vertices from `gl_VertexIndex`, the translator's prelude) into the
//! buffers it writes, reading its samplers (set 0) and the pack's
//! uniform block (set 1).

use majestix_core::backend::{Backend, Device as _, Graphics, Shader};
use majestix_core::desc::{BindingKind, ColorTarget, Format, LayoutEntry};
use majestix_vk::Vulkan;
use melon_shaderpack::ir::Program;

use super::ShaderCode;

pub(crate) struct ProgramGpu<B: Backend = Vulkan> {
    pub pipeline: B::Pipeline,
    /// Its samplers' set layout, at the pack's bindings.
    pub samplers: Vec<LayoutEntry>,
}

/// The set layout of `program`'s samplers.
pub(crate) fn sampler_layout(program: &Program) -> Vec<LayoutEntry> {
    program
        .samplers
        .iter()
        .map(|&(binding, _, _)| LayoutEntry {
            binding,
            kind: BindingKind::SampledTexture,
        })
        .collect()
}

impl<B: Backend> ProgramGpu<B> {
    /// `program` drawing into attachments of `formats`, its stages made
    /// by `code`.
    pub(super) fn new(
        device: &B::Device,
        program: &Program,
        formats: &[Format],
        code: ShaderCode<B>,
    ) -> anyhow::Result<Self> {
        let (vert, frag) = (code(&program.vertex), code(&program.fragment));
        let (vert, frag) = (
            vert.map_err(|e| anyhow::anyhow!("{}: vertex: {e:#}", program.name))?,
            frag.map_err(|e| anyhow::anyhow!("{}: fragment: {e:#}", program.name))?,
        );
        let samplers = sampler_layout(program);
        let colors: Vec<ColorTarget> = formats.iter().map(|&f| ColorTarget::new(f)).collect();
        let sets: [&[LayoutEntry]; 2] = [&samplers, &super::uniforms::LAYOUT];
        let pipeline = device.create_graphics_pipeline(&Graphics {
            sets: &sets,
            colors: &colors,
            ..Graphics::new(Shader::new(&*vert), Some(Shader::new(&*frag)))
        })?;
        Ok(Self { pipeline, samplers })
    }

    pub(super) fn retire(self, device: &B::Device) {
        device.retire_pipeline(self.pipeline);
    }
}
