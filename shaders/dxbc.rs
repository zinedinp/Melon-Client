// Melon's shaders for Direct3D 11, into `OUT_DIR`: built to SPIR-V
// (`spirv.rs`, included before this), then through SPIRV-Cross and Windows'
// own compiler to shader model 5.0 by majestix-shader-build with `directx`,
// as `<name>.dxbc` with their registers.

/// Every shader for shader model 5.0.
fn dxbc_shaders(out_dir: &str) {
    build_shaders(out_dir, false, &[]);
    let shaders = shaders(out_dir);
    let all: Vec<&Build> = SHADERS.iter().collect();
    majestix_shader_build::translate_all(&all, |build| shaders.dxbc(build))
        .unwrap_or_else(|e| panic!("{e}"));
}
