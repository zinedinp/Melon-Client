//! Melon's shaders for Direct3D 11 (`shaders/dxbc.rs`), for a Windows build.

include!("../../shaders/spirv.rs");
include!("../../shaders/dxbc.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some()
        && majestix_shader_build::Api::Direct3D11.require_tools("directx11")
    {
        dxbc_shaders(&out_dir);
    }
}
