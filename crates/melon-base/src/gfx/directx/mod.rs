//! The 2D base on Direct3D 12: the adapter through DXGI, majestix-dx12's
//! device on it, and the UI shaders as DXIL (SPIRV-Cross and DXC from the
//! Vulkan SPIR-V, `build.rs`). Feature level `11_0` is the floor; the
//! faster paths a newer driver has are majestix-dx12's to take.

pub mod device;
mod renderer2d;

pub(crate) use renderer2d::DirectX2d;

/// The DXIL of the shader `$name` a build script put into `OUT_DIR`:
/// `<name>.dxil` for shader model 6.0, `<name>.6_8.dxil` for 6.8 (empty
/// where nothing differs).
#[macro_export]
macro_rules! built_dxil {
    ($name:literal) => {
        $crate::gfx::directx::dxil(
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".dxil")),
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".6_8.dxil")),
        )
    };
}

/// The two builds of [`built_dxil`](crate::built_dxil) as one shader.
#[must_use]
pub const fn dxil(floor: &'static [u8], draw_parameters: &'static [u8]) -> majestix_dx12::Dxil {
    let draw_parameters = if draw_parameters.is_empty() {
        None
    } else {
        Some(draw_parameters)
    };
    majestix_dx12::Dxil::new(floor, draw_parameters)
}
