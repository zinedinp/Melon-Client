//! The renderer's shaders, compiled to SPIR-V into `OUT_DIR` by `glslc` and
//! checked by `spirv-val`.

use std::path::Path;
use std::process::Command;

/// Shader includes the UI shaders in `melon-base` use too (`glint.glsl`).
const SHARED_SHADERS: &str = "../melon-base/shaders";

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
        .arg(format!("-I{SHARED_SHADERS}"))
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

/// `world.frag`'s variants: the file each is compiled to, and its defines.
const WORLD_FRAGMENTS: [(&str, &[&str]); 12] = [
    // Full HDR's light groups that draw with the plain world shader.
    ("world_celestial.frag", &["HDR_GAIN=g.light_gain.y"]),
    ("world_lightning.frag", &["HDR_GAIN=g.light_gain.z"]),
    ("world_sky_glow.frag", &["HDR_GAIN=g.light_gain.x"]),
    ("world_glint.frag", &["GLINT"]),
    // Fully opaque terrain: no `discard`, so the depth test can run before
    // the fragment shader.
    ("world_solid.frag", &["SOLID", "TERRAIN"]),
    // Cutout terrain (`RenderPipelines.CUTOUT_TERRAIN`): alpha cutoff 0.5.
    (
        "world_cutout_terrain.frag",
        &["ALPHA_CUTOUT=0.5", "TERRAIN"],
    ),
    // Rain and snow: the texture times a colour with the light in it.
    ("world_weather.frag", &["WEATHER"]),
    // The cracks of a block being broken: the texture as it is, multiplied
    // onto the block by the blend.
    ("world_crumbling.frag", &["CRUMBLING"]),
    // The clouds: shaded colour only, faded by the clouds' fog end.
    ("world_clouds.frag", &["CLOUDS"]),
    // The boat's water patch: depth only, no cutout.
    ("world_water_mask.frag", &["WATER_MASK"]),
    // A texture slid by an offset (`APPLY_TEXTURE_MATRIX`).
    ("world_scroll.frag", &["SCROLL"]),
    // A glowing entity's flat outline colour (`core/rendertype_outline`).
    ("world_outline.frag", &["OUTLINE"]),
];

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed={SHARED_SHADERS}/glint.glsl");
    screen_shaders(&out_dir);
    hdr_output_shaders(&out_dir);
    world_shaders(&out_dir);
    terrain_shaders(&out_dir);
}

/// The UI (2D quads) and sky (3D cubemap) pipelines, the menu blur and a
/// shader pack's compose.
fn screen_shaders(out_dir: &str) {
    compile_shader("../../shaders/sky.vert", out_dir, "vertex");
    compile_shader("../../shaders/sky.frag", out_dir, "fragment");
    // The menu background blur: a full-screen triangle, one axis per run.
    compile_shader("../../shaders/blur.vert", out_dir, "vertex");
    compile_shader("../../shaders/blur.frag", out_dir, "fragment");
    // A shader pack's last image, and the frame kept while one loads.
    compile_shader("../../shaders/pack_compose.frag", out_dir, "fragment");
}

/// The HDR output pass, one variant per swapchain encoding, its stages in
/// `hdr/`. The vertex half is the blur's full-screen triangle.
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
    compile_shader("../../shaders/hdr_stats.comp", out_dir, "compute");
    // A screenshot's UI layer laid over the scene image.
    compile_shader("../../shaders/output_merge.frag", out_dir, "fragment");
}

/// The world's vertex shaders but the terrain's, and `world.frag`'s variants.
fn world_shaders(out_dir: &str) {
    for include in ["lightmap", "globals", "fog", "world_push", "world_fog"] {
        println!("cargo:rerun-if-changed=../../shaders/{include}.glsl");
    }
    // The sky's flat colour, faded into the fog.
    compile_shader("../../shaders/skydisc.vert", out_dir, "vertex");
    compile_shader("../../shaders/skydisc.frag", out_dir, "fragment");
    compile_shader("../../shaders/world.vert", out_dir, "vertex");
    // The same, each draw's offset read per `gl_InstanceIndex`: the
    // translucent terrain's multi-draws.
    compile_variant(
        "../../shaders/world.vert",
        out_dir,
        "vertex",
        "world_indirect.vert",
        &["INDIRECT"],
    );
    // Rain and snow: the texture's drop streaks placed per column.
    compile_shader("../../shaders/weather.vert", out_dir, "vertex");
    // Particles: a quad per instance.
    compile_shader("../../shaders/particle.vert", out_dir, "vertex");
    // Lines and points of a fixed width in pixels: outlines and gizmos.
    compile_shader("../../shaders/lines.vert", out_dir, "vertex");
    compile_shader("../../shaders/world.frag", out_dir, "fragment");
    for (name, defines) in WORLD_FRAGMENTS {
        compile_variant(
            "../../shaders/world.frag",
            out_dir,
            "fragment",
            name,
            defines,
        );
    }
}

/// The terrain's quads, their multi-draws, and the occlusion culling of those.
fn terrain_shaders(out_dir: &str) {
    // Terrain faces from `TerrainQuad`s and the quad table.
    compile_shader("../../shaders/terrain.vert", out_dir, "vertex");
    // The same, its section offsets read per `gl_DrawIndex` for multi-draws.
    compile_variant(
        "../../shaders/terrain.vert",
        out_dir,
        "vertex",
        "terrain_indirect.vert",
        &["INDIRECT"],
    );
    // The translucent terrain from compact quads, and the GPU test of their
    // vertices.
    println!("cargo:rerun-if-changed=../../shaders/translucent_quad.glsl");
    compile_shader("../../shaders/translucent.vert", out_dir, "vertex");
    compile_shader("../../shaders/translucent_check.comp", out_dir, "compute");
    compile_shader("../../shaders/unorm_check.comp", out_dir, "compute");
    // Those multi-draws, expanded per visible section from its record.
    compile_shader("../../shaders/expand.comp", out_dir, "compute");
    // Occlusion culling of those multi-draws: the depth pyramid, the phase 1
    // selection and the phase 2 test, and packing what each phase keeps.
    println!("cargo:rerun-if-changed=../../shaders/occlusion.glsl");
    compile_shader("../../shaders/hiz.comp", out_dir, "compute");
    compile_variant(
        "../../shaders/hiz.comp",
        out_dir,
        "compute",
        "hiz_level.comp",
        &["FROM_LEVEL"],
    );
    compile_shader("../../shaders/compact.comp", out_dir, "compute");
    compile_variant(
        "../../shaders/occlusion.comp",
        out_dir,
        "compute",
        "occlusion_select.comp",
        &["SELECT"],
    );
    compile_shader("../../shaders/occlusion.comp", out_dir, "compute");
}
