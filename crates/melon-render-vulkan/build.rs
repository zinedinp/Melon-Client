//! Melon's shaders, compiled to SPIR-V into `OUT_DIR` by `glslc` and
//! checked by `spirv-val`.

use std::process::Command;

include!("../../shaders/spirv.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    build_shaders(&out_dir, false, &[]);
}
