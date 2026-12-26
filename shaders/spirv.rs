// Melon's own shaders, compiled to SPIR-V into `OUT_DIR` by `glslc` and
// checked by `spirv-val`: the build fragment `melon-render-vulkan` builds
// them with, `melon-render` for its tests and `melon-render-opengl` before
// SPIRV-Cross (`include!("../../shaders/spirv.rs")`, from a crate in
// `crates/`).

/// Shader includes the UI shaders in `melon-base` use too (`glint.glsl`).
const SHARED_SHADERS: &str = "../melon-base/shaders";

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

/// One of Melon's shaders as built.
#[derive(Clone, Copy)]
struct Build {
    /// The source under `shaders/`.
    src: &'static str,
    stage: &'static str,
    /// The file it builds to, without `.spv`.
    out: &'static str,
    defines: &'static [&'static str],
    /// Built for the GL floor too: no compute, no storage buffer read in a
    /// vertex shader (the multi-draws' shaders are the fast GL path's), no
    /// HDR output.
    floor: bool,
}

/// `src` as it is.
const fn plain(src: &'static str, stage: &'static str) -> Build {
    Build {
        src,
        stage,
        out: src,
        defines: &[],
        floor: true,
    }
}

/// `src` built to `out` with `defines`.
const fn variant(
    src: &'static str,
    stage: &'static str,
    out: &'static str,
    defines: &'static [&'static str],
) -> Build {
    Build {
        src,
        stage,
        out,
        defines,
        floor: true,
    }
}

/// Not for the GL floor.
const fn fast(build: Build) -> Build {
    Build {
        floor: false,
        ..build
    }
}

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
    plain("sky.vert", "vertex"),
    plain("sky.frag", "fragment"),
    // The menu background blur: a full-screen triangle, one axis per run.
    plain("blur.vert", "vertex"),
    plain("blur.frag", "fragment"),
    // A shader pack's last image, and the frame kept while one loads.
    plain("pack_compose.frag", "fragment"),
    // The sky's flat colour, faded into the fog.
    plain("skydisc.vert", "vertex"),
    plain("skydisc.frag", "fragment"),
    // The fog's colour over the sky below the horizon (`SkyRenderer`'s
    // sky occluder): a full-screen triangle.
    plain("sky_occluder.vert", "vertex"),
    plain("sky_occluder.frag", "fragment"),
    // The sky's and the clouds' own targets laid into the scene (Improved
    // Fog's `BLIT_SKY`, `blit_clouds`).
    variant("scene_blit.frag", "fragment", "blit_sky.frag", &["SKY"]),
    variant(
        "scene_blit.frag",
        "fragment",
        "blit_clouds.frag",
        &["CLOUDS"],
    ),
    // The clouds into Improved Transparency's stages (`blitClouds(stage)`).
    variant(
        "scene_blit.frag",
        "fragment",
        "blit_clouds_oit_bounds.frag",
        &["CLOUDS", "OIT", "OIT_DEPTH_BOUNDS"],
    ),
    variant(
        "scene_blit.frag",
        "fragment",
        "blit_clouds_oit_transmittance.frag",
        &["CLOUDS", "OIT", "OIT_TRANSMITTANCE"],
    ),
    variant(
        "scene_blit.frag",
        "fragment",
        "blit_clouds_oit_accumulate.frag",
        &["CLOUDS", "OIT", "OIT_ACCUMULATE"],
    ),
    plain("world.vert", "vertex"),
    // The same, each draw's offset read per `gl_InstanceIndex`: the
    // translucent terrain's gathered draws (`cull::indirect`).
    variant("world.vert", "vertex", "world_indirect.vert", &["INDIRECT"]),
    // Rain and snow: the texture's drop streaks placed per column.
    plain("weather.vert", "vertex"),
    // Particles: a quad per instance.
    plain("particle.vert", "vertex"),
    // Lines and points of a fixed width in pixels: outlines and gizmos.
    plain("lines.vert", "vertex"),
    plain("world.frag", "fragment"),
    // Full HDR's light groups that draw with the plain world shader.
    variant("world.frag", "fragment", "world_celestial.frag", &["HDR_GAIN=g.light_gain.y"]),
    variant("world.frag", "fragment", "world_lightning.frag", &["HDR_GAIN=g.light_gain.z"]),
    variant("world.frag", "fragment", "world_sky_glow.frag", &["HDR_GAIN=g.light_gain.x"]),
    variant("world.frag", "fragment", "world_glint.frag", &["GLINT"]),
    // Fully opaque terrain: no `discard`, so the depth test can run before
    // the fragment shader.
    variant("world.frag", "fragment", "world_solid.frag", &["SOLID", "TERRAIN"]),
    // Cutout terrain (`RenderPipelines.CUTOUT_TERRAIN`): alpha cutoff 0.5.
    variant(
        "world.frag",
        "fragment",
        "world_cutout_terrain.frag",
        &["ALPHA_CUTOUT=0.5", "TERRAIN"],
    ),
    // Translucent terrain (`RenderPipelines.TRANSLUCENT_TERRAIN`): the
    // terrain's fog, and the boat's water mask (`CHECK_WATER_MASK`).
    variant(
        "world.frag",
        "fragment",
        "world_translucent_terrain.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN"],
    ),
    // Rain and snow: the texture times a colour with the light in it.
    variant("world.frag", "fragment", "world_weather.frag", &["WEATHER"]),
    // The cracks of a block being broken: the texture as it is, multiplied
    // onto the block by the blend.
    variant("world.frag", "fragment", "world_crumbling.frag", &["CRUMBLING"]),
    // The clouds: shaded colour only, faded by the clouds' fog end.
    variant("world.frag", "fragment", "world_clouds.frag", &["CLOUDS"]),
    // The boat's water patch: its depth into the water mask, no cutout.
    variant("world.frag", "fragment", "world_water_mask.frag", &["WATER_MASK"]),
    // A texture slid by an offset (`APPLY_TEXTURE_MATRIX`).
    variant("world.frag", "fragment", "world_scroll.frag", &["SCROLL"]),
    // The world border (`core/world_border`): slid, tinted, no fog.
    variant("world.frag", "fragment", "world_border.frag", &["WORLD_BORDER"]),
    // A glowing entity's flat outline colour (`core/rendertype_outline`).
    variant("world.frag", "fragment", "world_outline.frag", &["OUTLINE"]),
    // Improved Transparency's stages (vanilla 26.4's order-independent
    // transparency, `pass::oit`): the translucent terrain, the blended
    // models and particles, and the weather, each as the depth bounds,
    // the transmittance and the accumulated colour; then the full-screen
    // passes, the cull and the composite.
    variant(
        "world.frag",
        "fragment",
        "world_translucent_terrain_oit_bounds.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN", "OIT", "OIT_DEPTH_BOUNDS"],
    ),
    variant(
        "world.frag",
        "fragment",
        "world_translucent_terrain_oit_transmittance.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN", "OIT", "OIT_TRANSMITTANCE"],
    ),
    variant(
        "world.frag",
        "fragment",
        "world_translucent_terrain_oit_accumulate.frag",
        &["TERRAIN", "TRANSLUCENT_TERRAIN", "OIT", "OIT_ACCUMULATE"],
    ),
    variant("world.frag", "fragment", "world_oit_bounds.frag", &["OIT", "OIT_DEPTH_BOUNDS"]),
    variant(
        "world.frag",
        "fragment",
        "world_oit_transmittance.frag",
        &["OIT", "OIT_TRANSMITTANCE"],
    ),
    variant("world.frag", "fragment", "world_oit_accumulate.frag", &["OIT", "OIT_ACCUMULATE"]),
    variant(
        "world.frag",
        "fragment",
        "world_weather_oit_bounds.frag",
        &["WEATHER", "OIT", "OIT_DEPTH_BOUNDS"],
    ),
    variant(
        "world.frag",
        "fragment",
        "world_weather_oit_transmittance.frag",
        &["WEATHER", "OIT", "OIT_TRANSMITTANCE"],
    ),
    variant(
        "world.frag",
        "fragment",
        "world_weather_oit_accumulate.frag",
        &["WEATHER", "OIT", "OIT_ACCUMULATE"],
    ),
    variant("oit_pass.frag", "fragment", "oit_cull.frag", &["CULL"]),
    variant("oit_pass.frag", "fragment", "oit_composite.frag", &["COMPOSITE"]),
    // Terrain faces from `TerrainQuad`s and the quad table.
    plain("terrain.vert", "vertex"),
    // The same, its section offsets read per `gl_InstanceIndex`: the
    // gathered draws, as multi-draws or (no multi-draw) one by one.
    variant("terrain.vert", "vertex", "terrain_indirect.vert", &["INDIRECT"]),
    // The translucent terrain from compact quads.
    fast(plain("translucent.vert", "vertex")),
    // Those multi-draws, expanded per visible section from its record.
    fast(plain("expand.comp", "compute")),
    // Occlusion culling of those multi-draws: the depth pyramid, the phase 1
    // selection and the phase 2 test, and packing what each phase keeps.
    fast(plain("hiz.comp", "compute")),
    fast(variant("hiz.comp", "compute", "hiz_level.comp", &["FROM_LEVEL"])),
    fast(plain("compact.comp", "compute")),
    fast(variant("occlusion.comp", "compute", "occlusion_select.comp", &["SELECT"])),
    fast(plain("occlusion.comp", "compute")),
    // The HDR output pass, one variant per swapchain encoding, its stages
    // in `hdr/`; GL has no HDR output.
    fast(variant("output.frag", "fragment", "output_pq.frag", &["ENCODE_PQ"])),
    fast(variant("output.frag", "fragment", "output_hlg.frag", &["ENCODE_HLG"])),
    fast(variant("output.frag", "fragment", "output_scrgb.frag", &["ENCODE_SCRGB"])),
    fast(variant("output.frag", "fragment", "output_srgb.frag", &["ENCODE_SRGB"])),
    fast(variant("output.frag", "fragment", "output_linear.frag", &["ENCODE_LINEAR"])),
    fast(variant("output.frag", "fragment", "output_gamma22.frag", &["ENCODE_GAMMA22"])),
    // A screenshot's UI layer laid over the scene image.
    fast(plain("output_merge.frag", "fragment")),
    // Full HDR's frame statistics for the HDR10+ curve.
    fast(plain("hdr_stats.comp", "compute")),
];

/// Melon's shaders (`only_floor`: those of the GL floor), built with
/// `extra` defines.
fn build_shaders(out_dir: &str, only_floor: bool, extra: &[&str]) {
    for include in INCLUDES {
        println!("cargo:rerun-if-changed=../../shaders/{include}");
    }
    println!("cargo:rerun-if-changed={SHARED_SHADERS}/glint.glsl");
    for build in SHADERS.iter().filter(|b| b.floor || !only_floor) {
        let defines: Vec<&str> = build.defines.iter().chain(extra).copied().collect();
        compile_variant(
            &format!("../../shaders/{}", build.src),
            out_dir,
            build.stage,
            build.out,
            &defines,
        );
    }
}
