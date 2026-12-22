//! A pack's full-screen programs as pipelines: each draws a quad (six
//! vertices from `gl_VertexIndex`, the translator's prelude) into the
//! buffers it writes, reading its samplers (set 0) and the pack's
//! uniform block (set 1); a compute program dispatches with the same sets.

use majestix_core::backend::{Backend, Compute, Device as _, Graphics, Shader};
use majestix_core::desc::{BindingKind, ColorTarget, Format, LayoutEntry};
use melon_shaderpack::ir::{Kind, Program};
use melon_shaderpack::optifine::translate::is_image;

use super::ShaderCode;

pub(crate) struct ProgramGpu<B: Backend> {
    pub pipeline: B::Pipeline,
    /// Its samplers' set layout, at the pack's bindings.
    pub samplers: Vec<LayoutEntry>,
}

/// The set layout of `program`'s samplers and images.
pub(crate) fn sampler_layout(program: &Program) -> Vec<LayoutEntry> {
    program
        .samplers
        .iter()
        .map(|(binding, _, ty)| LayoutEntry {
            binding: *binding,
            kind: if is_image(ty) {
                BindingKind::StorageTexture
            } else {
                BindingKind::SampledTexture
            },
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
        let samplers = sampler_layout(program);
        let sets: [&[LayoutEntry]; 2] = [&samplers, &super::uniforms::LAYOUT];
        if program.kind == Kind::Compute {
            let stage = code(&program.vertex)
                .map_err(|e| anyhow::anyhow!("{}: compute: {e:#}", program.name))?;
            let pipeline = device.create_compute_pipeline(&Compute {
                shader: Shader::new(&*stage),
                sets: &sets,
                push: 0,
            })?;
            return Ok(Self { pipeline, samplers });
        }
        let (vert, frag) = (code(&program.vertex), code(&program.fragment));
        let (vert, frag) = (
            vert.map_err(|e| anyhow::anyhow!("{}: vertex: {e:#}", program.name))?,
            frag.map_err(|e| anyhow::anyhow!("{}: fragment: {e:#}", program.name))?,
        );
        let colors: Vec<ColorTarget> = formats.iter().map(|&f| ColorTarget::new(f)).collect();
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
