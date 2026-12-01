//! An image over the whole frame, in the scene's pass: a shader pack's
//! last image, turned upright (GL's images lie bottom row first), or the
//! frame kept while a pack loads. The blur's full-screen triangle.

use ash::vk;

use majestix_vk::Spirv;

use super::{Pass, PipelineDesc, depth_disabled};

pub(crate) const FRAG_SPV: Spirv = melon_base::built_shader!("pack_compose.frag");

/// `float flip`.
pub(crate) const PUSH_CONSTANT_SIZE: u32 = 4;

/// The compose pipeline, for `pass` and the passes compatible with it;
/// it samples through the texture set (`texture_layout`).
///
/// # Errors
///
/// Out of memory, or shaders the driver refuses.
pub(crate) fn create(
    device: &majestix_vk::Device,
    pass: &majestix_vk::Pass,
    texture_layout: majestix_vk::DescriptorSetLayout,
) -> anyhow::Result<Pass> {
    PipelineDesc {
        vert: &super::blur::VERT_SPV,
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
    .build(device, pass, texture_layout)
}
