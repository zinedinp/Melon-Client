//! Melon's shaders as the SPIR-V this crate's build compiled.

use melon_render::shaders::Shader;

include!("../../../shaders/spirv_table.rs");

/// `shader`'s SPIR-V, for any device.
pub(crate) fn code(
    _: &majestix_vk::Device,
    shader: Shader,
) -> &'static majestix_vk::Spirv<'static> {
    spirv_of(shader)
}
