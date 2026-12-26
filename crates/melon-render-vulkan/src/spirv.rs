//! Melon's shaders as the SPIR-V this crate's build compiled.

use majestix_vk::Spirv;
use melon_render::shaders::Shader;

/// `shader`'s SPIR-V, for any device.
pub(crate) fn code(_: &majestix_vk::Device, shader: Shader) -> &'static Spirv<'static> {
    melon_render::by_shader!(shader, Spirv<'static>, melon_base::built_shader)
}
