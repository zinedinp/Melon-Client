// Melon's shaders for Direct3D 11, into `OUT_DIR`: built to SPIR-V
// (`spirv.rs`), then through SPIRV-Cross and Windows' own compiler to shader
// model 5.0 (`hlsl.rs` and majestix-hlsl), as `<name>.dxbc` with their
// registers.

/// `<out_dir>/<name>.spv` for shader model 5.0.
fn translate_for_dx11(out_dir: &str, build: &Build) {
    let name = build.out;
    let (words, stage) = spirv_of(out_dir, build);
    let flat = majestix_hlsl::cli::Tools::default()
        .build_flat(&words, stage, std::path::Path::new(out_dir), name)
        .unwrap_or_else(|e| panic!("{name} as DXBC: {e}"));
    std::fs::write(format!("{out_dir}/{name}.dxbc"), flat.seal()).expect("the DXBC written");
}

/// Every shader for shader model 5.0.
fn dxbc_shaders(out_dir: &str) {
    build_shaders(out_dir, false, &[]);
    let all: Vec<&Build> = SHADERS.iter().collect();
    translate_all(&all, |build| translate_for_dx11(out_dir, build));
}
