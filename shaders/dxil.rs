// Melon's shaders as DXIL for Direct3D 12, into `OUT_DIR`: built to SPIR-V
// (`spirv.rs`, included before this), then through SPIRV-Cross and DXC by
// majestix-shader-build with `directx`. `<name>.dxil` is for shader model
// 6.0, `<name>.6_8.dxil` for 6.8, empty where nothing differs.

/// The shaders that write or move indirect draws, built once more with the
/// draws' bases in front (`majestix_core::backend::IndirectLayout`), to
/// `<name>` with `.based` before its stage.
const BASED: [Build; 2] = [
    variant("expand.comp", Compute, "expand.based.comp", &["DRAW_BASES"]),
    variant("compact.comp", Compute, "compact.based.comp", &["DRAW_BASES"]),
];

/// Every shader as DXIL.
fn dxil_shaders(out_dir: &str) {
    build_shaders(out_dir, false, &[]);
    let shaders = shaders(out_dir);
    for build in &BASED {
        shaders
            .compile(build, &[])
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let all: Vec<&Build> = SHADERS.iter().chain(&BASED).collect();
    majestix_shader_build::translate_all(&all, |build| shaders.dxil(build))
        .unwrap_or_else(|e| panic!("{e}"));
}
