//! Melon's shaders as DXIL (`shaders/dxil.rs`), for a Windows build.

include!("../../shaders/spirv.rs");
include!("../../shaders/dxil.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some()
        && majestix_shader_build::Api::Direct3D12.require_tools("directx12")
    {
        dxil_shaders(&out_dir);
    }
}
