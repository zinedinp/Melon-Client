//! Melon's shaders as the DXIL this crate's build wrote (`shaders/dxil.rs`).

use majestix_dx12::{Device, Dxil};
use melon_render::shaders::Shader;

/// `shader`'s DXIL; where the device's indirect draws carry their bases,
/// that build of the shaders writing them.
pub(crate) fn code(device: &Device, shader: Shader) -> &'static Dxil {
    static EXPAND_BASED: Dxil = melon_base::built_dxil!("expand.based.comp");
    static COMPACT_BASED: Dxil = melon_base::built_dxil!("compact.based.comp");
    let based = majestix_core::backend::Device::indirect_layout(device).prefix > 0;
    match shader {
        Shader::ExpandComp if based => &EXPAND_BASED,
        Shader::CompactComp if based => &COMPACT_BASED,
        shader => melon_render::by_shader!(shader, Dxil, melon_base::built_dxil),
    }
}
