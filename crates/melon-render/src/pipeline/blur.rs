//! The menu background blur.

use ash::vk;

use majestix_vk::Spirv;

use super::{Pass, PipelineDesc, depth_disabled};

pub(crate) const VERT_SPV: Spirv = melon_base::built_shader!("blur.vert");
pub(crate) const FRAG_SPV: Spirv = melon_base::built_shader!("blur.frag");

/// `vec2 texel_step`, `float radius`, padded to a `vec4`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 16;

/// The blur pipeline, for `pass` and the passes compatible with it.
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create(
    device: &majestix_vk::Device,
    pass: &majestix_vk::Pass,
    descriptor_set_layout: majestix_vk::DescriptorSetLayout,
) -> anyhow::Result<Pass> {
    PipelineDesc {
        vert: &VERT_SPV,
        frag: &FRAG_SPV,
        push_constant_size: PUSH_CONSTANT_SIZE,
        push_stages: vk::ShaderStageFlags::FRAGMENT,
        vertex_stride: 0,
        attributes: &[],
        instance: None,
        used_locations: None,
        cull: vk::CullModeFlags::NONE,
        depth: depth_disabled(),
        blend: vk::PipelineColorBlendAttachmentState::default()
            .color_write_mask(vk::ColorComponentFlags::RGBA)
            .blend_enable(false),
        extra_sets: &[],
        depth_bias: None,
    }
    .build(device, pass, descriptor_set_layout)
}
