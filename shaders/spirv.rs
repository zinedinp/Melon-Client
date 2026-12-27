// Melon's own shaders, compiled to SPIR-V into `OUT_DIR` by
// majestix-shader-build (`glslc`, checked by `spirv-val`): the build
// fragment `melon-render-vulkan` builds them with, `melon-render` for its
// tests and `melon-render-opengl` before SPIRV-Cross
// (`include!("../../shaders/spirv.rs")`, from a crate in `crates/` that
// builds on majestix-shader-build).

use majestix_shader_build::Stage::{Compute, Fragment, Vertex};
use majestix_shader_build::{Build, Shaders, fast, plain, variant};

/// Shader includes the UI shaders in `melon-base` use too (`glint.glsl`).
const SHARED_SHADERS: &str = "../melon-base/shaders";

/// The includes the shaders share.
const INCLUDES: [&str; 19] = [
    "lightmap.glsl",
    "globals.glsl",
    "fog.glsl",
    "world_push.glsl",
    "world_fog.glsl",
    "unpack.glsl",
    "translucent_quad.glsl",
    "occlusion.glsl",
    "sky_occluder.glsl",
    "oit.glsl",
    "hdr/params.glsl",
    "hdr/decode.glsl",
    "hdr/pq.glsl",
    "hdr/expand.glsl",
    "hdr/tone.glsl",
    "hdr/compose.glsl",
    "hdr/gamut.glsl",
    "hdr/encode.glsl",
    "hdr/pattern.glsl",
];

/// Every one of Melon's shaders the renderer names
/// (`melon_render::shaders::Shader`).
const SHADERS: [Build; 62] = [
    // The sky (a cubemap).
    plain("sky.vert", Vertex),
    plain("sky.frag", Fragment),
    // The menu background blur: a full-screen triangle, one axis per run.
    plain("blur.vert", Vertex),
    plain("blur.frag", Fragment),
    // A shader pack's last image, and the frame kept while one loads.
    plain("pack_compose.frag", Fragment),
    // The sky's flat colour, faded into the fog.
    plain("skydisc.vert", Vertex),
    plain("skydisc.frag", Fragment),
    // The fog's colour over the sky below the horizon (`SkyRenderer`'s
    // sky occluder): a full-screen triangle.
    plain("sky_occluder.vert", Vertex),
    plain("sky_occluder.frag", Fragment),
    // The sky's and the clouds' own targets laid into the scene (Improved
    // Fog's `BLIT_SKY`, `blit_clouds`).
    variant("scene_blit.frag", Fragment, "blit_sky.frag", &["SKY"]),
    variant(
        "scene_blit.frag",
        Fragment,
        "blit_clouds.frag",
        &["CLOUDS"],
    ),
    // The clouds into Improved Transparency's stages (`blitClouds(stage)`).
    variant(
        "scene_blit.frag",
        Fragment,
        "blit_clouds_oit_bounds.frag",
        &["CLOUDS", "OIT", "OIT_DEPTH_BOUNDS"],
    ),
    variant(
        "scene_blit.frag",
        Fragment,
        "blit_clouds_oit_transmittance.frag",
        &["CLOUDS", "OIT", "OIT_TRANSMITTANCE"],
    ),
    variant(
        "scene_blit.frag",
        Fragment,
        "blit_clouds_oit_accumulate.frag",
        &["CLOUDS", "OIT", "OIT_ACCUMULATE"],
    ),
    plain("world.vert", Vertex),
    // The same, each draw's offset read per `gl_InstanceIndex`: the
    // translucent terrain's gathered draws (`cull::indirect`).
    variant("world.vert", Vertex, "world_indirect.vert", &["INDIRECT"]),
    // Rain and snow: the texture's drop streaks placed per column.
    plain("weather.vert", Vertex),
    // Particles: a quad per instance.
    plain("particle.vert", Vertex),
    // Lines and points of a fixed width in pixels: outlines and gizmos.
    plain("lines.vert", Vertex),
    plain("world.frag", Fragment),
    // Full HDR's light groups that draw with the plain world shader.
    variant("world.frag", Fragment, "world_celestial.frag", &["HDR_GAIN=g.light_gain.y"]),
    variant("world.frag", Fragment, "world_lightning.frag", &["HDR_GAIN=g.light_gain.z"]),
    variant("world.frag", Fragment, "world_sky_glow.frag", &["HDR_GAIN=g.light_gain.x"]),
    variant("world.frag", Fragment, "world_glint.frag", &["GLINT"]),
    // Fully opaque terrain: no `discard`, so the depth test can run before
    // the fragment shader.
    variant("world.frag", Fragment, "world_solid.frag", &["SOLID", "TERRAIN"]),
    // Cutout terrain (`RenderPipelines.CUTOUT_TERRAIN`): alpha cutoff 0.5.
    variant(
        "world.frag",
        Fragment,
        "world_cutout_terrain.frag",
        &["ALPHA_CUTOUT=0.5", "TERRAIN"],
    ),
    // Translucent terrain (`RenderPipelines.TRANSLUCENT_TERRAIN`): the
    // terrain's fog, and the boat's water mask (`CHECK_WATER_MASK`).
    variant(
        "world.frag",
        Fragment,
        "world_translucent_terrain.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN"],
    ),
    // Rain and snow: the texture times a colour with the light in it.
    variant("world.frag", Fragment, "world_weather.frag", &["WEATHER"]),
    // The cracks of a block being broken: the texture as it is, multiplied
    // onto the block by the blend.
    variant("world.frag", Fragment, "world_crumbling.frag", &["CRUMBLING"]),
    // The clouds: shaded colour only, faded by the clouds' fog end.
    variant("world.frag", Fragment, "world_clouds.frag", &["CLOUDS"]),
    // The boat's water patch: its depth into the water mask, no cutout.
    variant("world.frag", Fragment, "world_water_mask.frag", &["WATER_MASK"]),
    // A texture slid by an offset (`APPLY_TEXTURE_MATRIX`).
    variant("world.frag", Fragment, "world_scroll.frag", &["SCROLL"]),
    // The world border (`core/world_border`): slid, tinted, no fog.
    variant("world.frag", Fragment, "world_border.frag", &["WORLD_BORDER"]),
    // A glowing entity's flat outline colour (`core/rendertype_outline`).
    variant("world.frag", Fragment, "world_outline.frag", &["OUTLINE"]),
    // Improved Transparency's stages (vanilla 26.4's order-independent
    // transparency, `pass::oit`): the translucent terrain, the blended
    // models and particles, and the weather, each as the depth bounds,
    // the transmittance and the accumulated colour; then the full-screen
    // passes, the cull and the composite.
    variant(
        "world.frag",
        Fragment,
        "world_translucent_terrain_oit_bounds.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN", "OIT", "OIT_DEPTH_BOUNDS"],
    ),
    variant(
        "world.frag",
        Fragment,
        "world_translucent_terrain_oit_transmittance.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN", "OIT", "OIT_TRANSMITTANCE"],
    ),
    variant(
        "world.frag",
        Fragment,
        "world_translucent_terrain_oit_accumulate.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN", "OIT", "OIT_ACCUMULATE"],
    ),
    variant("world.frag", Fragment, "world_oit_bounds.frag", &["OIT", "OIT_DEPTH_BOUNDS"]),
    variant(
        "world.frag",
        Fragment,
        "world_oit_transmittance.frag",
        &["OIT", "OIT_TRANSMITTANCE"],
    ),
    variant("world.frag", Fragment, "world_oit_accumulate.frag", &["OIT", "OIT_ACCUMULATE"]),
    variant(
        "world.frag",
        Fragment,
        "world_weather_oit_bounds.frag",
        &["WEATHER", "OIT", "OIT_DEPTH_BOUNDS"],
    ),
    variant(
        "world.frag",
        Fragment,
        "world_weather_oit_transmittance.frag",
        &["WEATHER", "OIT", "OIT_TRANSMITTANCE"],
    ),
    variant(
        "world.frag",
        Fragment,
        "world_weather_oit_accumulate.frag",
        &["WEATHER", "OIT", "OIT_ACCUMULATE"],
    ),
    variant("oit_pass.frag", Fragment, "oit_cull.frag", &["CULL"]),
    variant("oit_pass.frag", Fragment, "oit_composite.frag", &["COMPOSITE"]),
    // Terrain faces from `TerrainQuad`s and the quad table.
    plain("terrain.vert", Vertex),
    // The same, its section offsets read per `gl_InstanceIndex`: the
    // gathered draws, as multi-draws or (no multi-draw) one by one.
    variant("terrain.vert", Vertex, "terrain_indirect.vert", &["INDIRECT"]),
    // The translucent terrain from compact quads.
    fast(plain("translucent.vert", Vertex)),
    // Those multi-draws, expanded per visible section from its record.
    fast(plain("expand.comp", Compute)),
    // Occlusion culling of those multi-draws: the depth pyramid, the phase 1
    // selection and the phase 2 test, and packing what each phase keeps.
    fast(plain("hiz.comp", Compute)),
    fast(variant("hiz.comp", Compute, "hiz_level.comp", &["FROM_LEVEL"])),
    fast(plain("compact.comp", Compute)),
    fast(variant("occlusion.comp", Compute, "occlusion_select.comp", &["SELECT"])),
    fast(plain("occlusion.comp", Compute)),
    // The HDR output pass, one variant per swapchain encoding, its stages
    // in `hdr/`; GL has no HDR output.
    fast(variant("output.frag", Fragment, "output_pq.frag", &["ENCODE_PQ"])),
    fast(variant("output.frag", Fragment, "output_hlg.frag", &["ENCODE_HLG"])),
    fast(variant("output.frag", Fragment, "output_scrgb.frag", &["ENCODE_SCRGB"])),
    fast(variant("output.frag", Fragment, "output_srgb.frag", &["ENCODE_SRGB"])),
    fast(variant("output.frag", Fragment, "output_linear.frag", &["ENCODE_LINEAR"])),
    fast(variant("output.frag", Fragment, "output_gamma22.frag", &["ENCODE_GAMMA22"])),
    // A screenshot's UI layer laid over the scene image.
    fast(plain("output_merge.frag", Fragment)),
    // Full HDR's frame statistics for the HDR10+ curve.
    fast(plain("hdr_stats.comp", Compute)),
];

/// Where Melon's shaders lie, built into `out_dir`.
fn shaders(out_dir: &str) -> Shaders<'_> {
    Shaders {
        dir: "../../shaders",
        include_dirs: &[SHARED_SHADERS],
        out_dir,
    }
}

/// Melon's shaders (`only_floor`: those of the GL floor), built with
/// `extra` defines.
fn build_shaders(out_dir: &str, only_floor: bool, extra: &[&str]) {
    let shaders = shaders(out_dir);
    shaders.watch(&INCLUDES);
    println!("cargo:rerun-if-changed={SHARED_SHADERS}/glint.glsl");
    shaders
        .compile_all(&SHADERS, only_floor, extra)
        .unwrap_or_else(|e| panic!("{e}"));
}
