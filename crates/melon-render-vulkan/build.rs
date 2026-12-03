//! The HDR output's shaders, compiled to SPIR-V into `OUT_DIR` by `glslc`
//! and checked by `spirv-val`.

use std::path::Path;
use std::process::Command;

fn compile_shader(src: &str, out_dir: &str, stage: &str) {
    let file_name = Path::new(src).file_name().unwrap().to_str().unwrap();
    compile_variant(src, out_dir, stage, file_name, &[]);
}

/// `src` compiled with `defines` set, to `<out_dir>/<out_name>.spv`.
fn compile_variant(src: &str, out_dir: &str, stage: &str, out_name: &str, defines: &[&str]) {
    let out_path = format!("{out_dir}/{out_name}.spv");
    let status = Command::new("glslc")
        // SPIR-V 1.0: every Vulkan version from 1.0 on takes it.
        .arg("--target-env=vulkan1.0")
        .arg(format!("-fshader-stage={stage}"))
        .args(defines.iter().map(|define| format!("-D{define}")))
        .arg(src)
        .arg("-o")
        .arg(&out_path)
        .status()
        .unwrap_or_else(|e| panic!("failed to run glslc (is it installed?): {e}"));
    assert!(status.success(), "glslc failed to compile {src}");
    let status = Command::new("spirv-val")
        .arg("--target-env")
        .arg("vulkan1.0")
        .arg(&out_path)
        .status()
        .unwrap_or_else(|e| panic!("failed to run spirv-val (is it installed?): {e}"));
    assert!(status.success(), "spirv-val rejected {out_path}");
    println!("cargo:rerun-if-changed={src}");
}

/// The HDR output pass, one variant per swapchain encoding, its stages in
/// `hdr/`. The vertex half is the menu blur's full-screen triangle.
fn hdr_output_shaders(out_dir: &str) {
    for stage in [
        "params", "decode", "pq", "expand", "tone", "compose", "gamut", "encode", "pattern",
    ] {
        println!("cargo:rerun-if-changed=../../shaders/hdr/{stage}.glsl");
    }
    for (name, define) in [
        ("output_pq.frag", "ENCODE_PQ"),
        ("output_hlg.frag", "ENCODE_HLG"),
        ("output_scrgb.frag", "ENCODE_SCRGB"),
        ("output_srgb.frag", "ENCODE_SRGB"),
        ("output_linear.frag", "ENCODE_LINEAR"),
        ("output_gamma22.frag", "ENCODE_GAMMA22"),
    ] {
        compile_variant(
            "../../shaders/output.frag",
            out_dir,
            "fragment",
            name,
            &[define],
        );
    }
    // The full-screen triangle the passes draw.
    compile_shader("../../shaders/blur.vert", out_dir, "vertex");
    // Full HDR's frame statistics for the HDR10+ curve.
    compile_shader("../../shaders/hdr_stats.comp", out_dir, "compute");
    // A screenshot's UI layer laid over the scene image.
    compile_shader("../../shaders/output_merge.frag", out_dir, "fragment");
}

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    hdr_output_shaders(&out_dir);
}
