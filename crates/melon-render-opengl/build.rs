//! Melon's shaders as GLSL 330 for the GL floor (`shaders/glsl.rs`).

use std::process::Command;

include!("../../shaders/spirv.rs");
include!("../../shaders/glsl.rs");

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    glsl_shaders(&out_dir);
}
