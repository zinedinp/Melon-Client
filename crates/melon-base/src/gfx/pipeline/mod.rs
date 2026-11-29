//! Pipeline building shared by the passes, and the GUI's [`ui`] pipeline.

pub mod cache;
pub mod ui;

use ash::vk;
use majestix_vk::{DepthBias, DepthTest, DescriptorSetLayout, Graphics, Shader};

/// A built pipeline and its layout, the layer's: retired, not destroyed.
/// The raw handles are there for the passes that still record raw.
#[derive(Clone, Copy)]
pub struct Pass {
    pub layout: vk::PipelineLayout,
    pub pipeline: vk::Pipeline,
    /// The layer's handles of the two.
    pub handles: (majestix_vk::PipelineLayout, majestix_vk::Pipeline),
}

impl Pass {
    /// Destroyed once the frames that bound it are done.
    pub fn retire(&self, device: &majestix_vk::Device) {
        device.retire(self.handles.1);
        device.retire(self.handles.0);
    }
}

/// A shader module from SPIR-V bytes.
///
/// # Errors
///
/// Not SPIR-V words, or out of memory.
///
/// # Safety
///
/// `spirv` must be valid SPIR-V for the device.
pub unsafe fn create_shader_module(
    device: &majestix_vk::Device,
    spirv: &[u8],
) -> anyhow::Result<majestix_vk::ShaderModule> {
    let words = ash::util::read_spv(&mut std::io::Cursor::new(spirv))?;
    // SAFETY: the caller's promise.
    Ok(unsafe { device.create_shader_module(&words) }?)
}

/// What sets one pipeline apart from the others.
pub struct PipelineDesc<'a> {
    pub vert: &'a [u8],
    pub frag: &'a [u8],
    pub push_constant_size: u32,
    /// The stages that read the push constants.
    pub push_stages: vk::ShaderStageFlags,
    pub vertex_stride: u32,
    /// Format and offset per attribute, at locations `0..`.
    pub attributes: &'a [(vk::Format, u32)],
    /// A second binding read per instance: its stride and its attributes,
    /// at the locations after [`Self::attributes`]'.
    pub instance: Option<(u32, &'a [(vk::Format, u32)])>,
    /// The locations the vertex shader reads, when not all of them.
    pub used_locations: Option<&'a [u32]>,
    pub cull: vk::CullModeFlags,
    pub depth: vk::PipelineDepthStencilStateCreateInfo<'a>,
    pub blend: vk::PipelineColorBlendAttachmentState,
    /// The layouts of the sets after the texture's (set 0): sets 1, 2, ...
    pub extra_sets: &'a [DescriptorSetLayout],
    /// Depth bias, constant and by slope (vanilla's `DepthStencilState`).
    pub depth_bias: Option<(f32, f32)>,
}

impl PipelineDesc<'_> {
    /// The pipeline and its layout, for `pass` and the passes compatible
    /// with it, built with the device's installed cache.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    ///
    /// # Safety
    ///
    /// The shaders are valid SPIR-V for the device and match the layout.
    pub unsafe fn build(
        &self,
        device: &majestix_vk::Device,
        pass: &majestix_vk::Pass,
        texture_layout: DescriptorSetLayout,
    ) -> anyhow::Result<Pass> {
        let mut sets = vec![texture_layout];
        sets.extend_from_slice(self.extra_sets);
        let push = [vk::PushConstantRange::default()
            .stage_flags(self.push_stages)
            .offset(0)
            .size(self.push_constant_size)];
        let push: &[vk::PushConstantRange] = if self.push_constant_size == 0 {
            &[]
        } else {
            &push
        };
        let layout = device.create_pipeline_layout(&sets, push)?;
        // SAFETY: the caller's promise, passed on.
        let pipeline = unsafe { self.build_pipeline(device, pass, layout) };
        match pipeline {
            Ok(pipeline) => Ok(Pass {
                layout: layout.raw(),
                pipeline: pipeline.raw(),
                handles: (layout, pipeline),
            }),
            Err(e) => {
                device.retire(layout);
                Err(e)
            }
        }
    }

    unsafe fn build_pipeline(
        &self,
        device: &majestix_vk::Device,
        pass: &majestix_vk::Pass,
        layout: majestix_vk::PipelineLayout,
    ) -> anyhow::Result<majestix_vk::Pipeline> {
        // SAFETY: the caller's promise.
        let vert = unsafe { create_shader_module(device, self.vert) }?;
        // SAFETY: as above.
        let frag = match unsafe { create_shader_module(device, self.frag) } {
            Ok(module) => module,
            Err(e) => {
                device.retire(vert);
                return Err(e);
            }
        };
        let mut bindings = Vec::new();
        if !self.attributes.is_empty() {
            bindings.push(
                vk::VertexInputBindingDescription::default()
                    .binding(0)
                    .stride(self.vertex_stride)
                    .input_rate(vk::VertexInputRate::VERTEX),
            );
        }
        if let Some((stride, _)) = self.instance {
            bindings.push(
                vk::VertexInputBindingDescription::default()
                    .binding(1)
                    .stride(stride)
                    .input_rate(vk::VertexInputRate::INSTANCE),
            );
        }
        let mut attributes: Vec<_> = (0u32..)
            .zip(self.attributes)
            .filter(|&(location, _)| {
                self.used_locations
                    .is_none_or(|used| used.contains(&location))
            })
            .map(|(location, &(format, offset))| {
                vk::VertexInputAttributeDescription::default()
                    .location(location)
                    .binding(0)
                    .format(format)
                    .offset(offset)
            })
            .collect();
        if let Some((_, instanced)) = self.instance {
            let first = self.attributes.len() as u32;
            attributes.extend((first..).zip(instanced).map(|(location, &(format, offset))| {
                vk::VertexInputAttributeDescription::default()
                    .location(location)
                    .binding(1)
                    .format(format)
                    .offset(offset)
            }));
        }
        let blend = [self.blend];
        let mut desc = Graphics::new(layout, Shader::main(vert), Some(Shader::main(frag)));
        desc.bindings = &bindings;
        desc.attributes = &attributes;
        desc.cull = self.cull;
        desc.front = vk::FrontFace::COUNTER_CLOCKWISE;
        desc.depth = (self.depth.depth_test_enable == vk::TRUE).then_some(DepthTest {
            write: self.depth.depth_write_enable == vk::TRUE,
            compare: self.depth.depth_compare_op,
        });
        desc.depth_bias = self.depth_bias.map(|(constant, slope)| DepthBias {
            constant,
            clamp: 0.0,
            slope,
        });
        desc.blend = &blend;
        desc.cache = cache::of(device);
        let pipeline = device.create_graphics_pipeline(pass, &desc);
        device.retire(vert);
        device.retire(frag);
        Ok(pipeline?)
    }
}

/// `sky`/`ui` don't test or write depth.
pub fn depth_disabled<'a>() -> vk::PipelineDepthStencilStateCreateInfo<'a> {
    vk::PipelineDepthStencilStateCreateInfo::default()
        .depth_test_enable(false)
        .depth_write_enable(false)
}

/// `data` as push-constant bytes.
pub fn push_constant_bytes(data: &[f32], size: u32) -> &[u8] {
    let bytes = numerobis::elem::as_bytes(data);
    assert_eq!(bytes.len(), size as usize);
    bytes
}
