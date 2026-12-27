//! Melon's shaders as SPIR-V for the renderer's Vulkan tests (`vk_check`),
//! with the tests' own compute checks.

include!("../../shaders/spirv.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    build_shaders(&out_dir, false, &[]);
    // The GPU tests of the compact quads' vertices and the UNORM table.
    for test in ["translucent_check.comp", "unorm_check.comp"] {
        shaders(&out_dir)
            .compile_as(test, Compute, test, &[])
            .unwrap_or_else(|e| panic!("{e}"));
    }
}
