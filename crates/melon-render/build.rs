//! Melon's shaders as SPIR-V for the renderer's Vulkan tests (`vk_check`),
//! with the tests' own compute checks.

use std::path::Path;
use std::process::Command;

include!("../../shaders/spirv.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    melon_shaders(&out_dir);
    // The GPU tests of the compact quads' vertices and the UNORM table.
    compile_shader("../../shaders/translucent_check.comp", &out_dir, "compute");
    compile_shader("../../shaders/unorm_check.comp", &out_dir, "compute");
}
