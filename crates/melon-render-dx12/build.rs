//! Melon's shaders as DXIL (`shaders/dxil.rs`), for a Windows build.

use std::process::Command;

include!("../../shaders/spirv.rs");
include!("../../shaders/directx.rs");
include!("../../shaders/hlsl.rs");
include!("../../shaders/dxil.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() && directx_tools("directx12") {
        dxil_shaders(&out_dir);
    }
}
