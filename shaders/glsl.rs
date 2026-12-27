// Melon's shaders as GLSL 330 for the GL floor, into `OUT_DIR`: built to
// SPIR-V with `MELON_GL_FLOOR` (`spirv.rs`, included before this), then
// translated by majestix-shader-build with `gl`. A vertex shader comes
// twice: `<name>.glsl` where `glClipControl` makes depth zero to one,
// `<name>.fixup.glsl` mapping it to GL's -1 to 1 elsewhere.

/// The floor's shaders as GLSL, vertex shaders in both depth conventions.
fn glsl_shaders(out_dir: &str) {
    build_shaders(out_dir, true, &["MELON_GL_FLOOR"]);
    shaders(out_dir)
        .glsl_floor(&SHADERS, majestix_shader_build::Glsl::Core330)
        .unwrap_or_else(|e| panic!("{e}"));
}
