//! Pipeline building shared by the passes, and the GUI's [`ui`] pipeline.

pub mod cache;
pub mod ui;

use ash::vk;
use majestix_vk::{DepthBias, DepthTest, DescriptorSetLayout, Graphics, Shader, Spirv};
use miraculix::cast::Cast;

/// A built pipeline and its layout, the layer's: retired, not destroyed.
#[derive(Clone, Copy)]
pub struct Pass {
    pub layout: majestix_vk::PipelineLayout,
    pub pipeline: majestix_vk::Pipeline,
}

impl Pass {
    /// Destroyed once the frames that bound it are done.
    pub fn retire(&self, device: &majestix_vk::Device) {
        device.retire(self.pipeline);
        device.retire(self.layout);
    }
}

/// `<name>.spv`, which the crate's `build.rs` compiled into its `OUT_DIR`.
#[macro_export]
macro_rules! built_shader {
    ($name:literal) => {
        // SAFETY: `build.rs` compiles every shader with glslc for Vulkan 1.0
        // and checks it with spirv-val.
        unsafe {
            ::majestix_vk::Spirv::from_bytes(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/",
                $name,
                ".spv"
            )))
        }
    };
}

/// What sets one pipeline apart from the others.
pub struct PipelineDesc<'a> {
    pub vert: &'a Spirv<'a>,
    pub frag: &'a Spirv<'a>,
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
    pub fn build(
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
        match self.build_pipeline(device, pass, layout) {
            Ok(pipeline) => Ok(Pass { layout, pipeline }),
            Err(e) => {
                device.retire(layout);
                Err(e)
            }
        }
    }

    fn build_pipeline(
        &self,
        device: &majestix_vk::Device,
        pass: &majestix_vk::Pass,
        layout: majestix_vk::PipelineLayout,
    ) -> anyhow::Result<majestix_vk::Pipeline> {
        let vert = device.create_shader(self.vert)?;
        let frag = match device.create_shader(self.frag) {
            Ok(module) => module,
            Err(e) => {
                device.retire(vert);
                return Err(e.into());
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
            let first = self.attributes.len().wrapping_as::<u32>();
            attributes.extend(
                (first..)
                    .zip(instanced)
                    .map(|(location, &(format, offset))| {
                        vk::VertexInputAttributeDescription::default()
                            .location(location)
                            .binding(1)
                            .format(format)
                            .offset(offset)
                    }),
            );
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
///
/// # Panics
///
/// When `data` isn't `size` bytes.
#[must_use]
pub fn push_constant_bytes(data: &[f32], size: u32) -> &[u8] {
    let bytes = numerobis::elem::as_bytes(data);
    assert_eq!(bytes.len(), size as usize);
    bytes
}
