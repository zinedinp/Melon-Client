//! Melon's shaders and the HDR output's, compiled to SPIR-V into
//! `OUT_DIR` by `glslc` and checked by `spirv-val`.

use std::process::Command;

include!("../../shaders/spirv.rs");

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
    // Full HDR's frame statistics for the HDR10+ curve.
    compile_variant(
        "../../shaders/hdr_stats.comp",
        out_dir,
        "compute",
        "hdr_stats.comp",
        &[],
    );
    // A screenshot's UI layer laid over the scene image.
    compile_variant(
        "../../shaders/output_merge.frag",
        out_dir,
        "fragment",
        "output_merge.frag",
        &[],
    );
}

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    build_shaders(&out_dir, false, &[]);
    hdr_output_shaders(&out_dir);
}
