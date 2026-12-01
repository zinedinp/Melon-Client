//! A pack's full-screen programs as pipelines: each draws a quad (six
//! vertices from `gl_VertexIndex`, the translator's prelude) into the
//! buffers it writes, reading its samplers (set 0) and the pack's
//! uniform block (set 1).

use ash::vk;
use majestix_vk::{
    Attachment, Binding, DescriptorSetLayout, Device, Graphics, Pipeline, PipelineCache,
    PipelineLayout, Shader, Spirv,
};
use melon_shaderpack::ir::Program;

/// The first word of SPIR-V.
const MAGIC: u32 = 0x0723_0203;

pub(crate) struct ProgramGpu {
    /// Its attachments: loaded, so what a pass leaves unwritten stays.
    pub pass: majestix_vk::Pass,
    pub pipeline: Pipeline,
    pub layout: PipelineLayout,
    /// Its samplers, at the pack's bindings.
    pub set_layout: DescriptorSetLayout,
}

impl ProgramGpu {
    /// `program` drawing into attachments of `formats`; `uniforms` is the
    /// block's set layout.
    pub(super) fn new(
        device: &Device,
        program: &Program,
        formats: &[vk::Format],
        uniforms: DescriptorSetLayout,
        cache: Option<PipelineCache>,
    ) -> anyhow::Result<Self> {
        for (stage, words) in [("vertex", &program.vertex), ("fragment", &program.fragment)] {
            anyhow::ensure!(
                words.first() == Some(&MAGIC),
                "{}: no {stage} SPIR-V",
                program.name
            );
        }
        let bindings: Vec<Binding> = program
            .samplers
            .iter()
            .map(|&(binding, _, _)| Binding {
                binding,
                ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
                count: 1,
                stages: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
            })
            .collect();
        let set_layout = device.create_descriptor_set_layout(&bindings)?;
        let layout = match device.create_pipeline_layout(&[set_layout, uniforms], &[]) {
            Ok(layout) => layout,
            Err(e) => {
                device.retire(set_layout);
                return Err(e.into());
            }
        };
        let colors: Vec<Attachment> = formats.iter().map(|&f| Attachment::loaded(f)).collect();
        let made = majestix_vk::Pass::new(device, &colors, None)
            .map_err(anyhow::Error::from)
            .and_then(|pass| {
                let pipeline = create_pipeline(device, &pass, layout, program, cache)?;
                Ok((pass, pipeline))
            });
        match made {
            Ok((pass, pipeline)) => Ok(Self {
                pass,
                pipeline,
                layout,
                set_layout,
            }),
            Err(e) => {
                device.retire(layout);
                device.retire(set_layout);
                Err(e)
            }
        }
    }

    pub(super) fn retire(self, device: &Device) {
        device.retire(self.pipeline);
        device.retire(self.layout);
        device.retire(self.set_layout);
    }
}

fn create_pipeline(
    device: &Device,
    pass: &majestix_vk::Pass,
    layout: PipelineLayout,
    program: &Program,
    cache: Option<PipelineCache>,
) -> anyhow::Result<Pipeline> {
    // SAFETY: shaderc's output for Vulkan 1.0 (`melon_shaderpack::compile`),
    // or the cache's copy of it, checked against its hash when read.
    let (vert, frag) = unsafe {
        (
            Spirv::from_vec(program.vertex.clone()),
            Spirv::from_vec(program.fragment.clone()),
        )
    };
    let vert = device.create_shader(&vert)?;
    let frag = match device.create_shader(&frag) {
        Ok(frag) => frag,
        Err(e) => {
            device.retire(vert);
            return Err(e.into());
        }
    };
    let blend = vec![majestix_vk::render::pipeline::OPAQUE; pass.colors().len()];
    let mut desc = Graphics::new(layout, Shader::main(vert), Some(Shader::main(frag)));
    desc.blend = &blend;
    desc.cache = cache;
    let pipeline = device.create_graphics_pipeline(pass, &desc);
    device.retire(vert);
    device.retire(frag);
    Ok(pipeline?)
}
