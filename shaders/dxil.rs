// Melon's shaders as DXIL for Direct3D 12, into `OUT_DIR`: built to SPIR-V
// (`spirv.rs`), then through SPIRV-Cross and DXC (`hlsl.rs` and
// majestix-hlsl). `<name>.dxil` is for shader model 6.0, `<name>.6_8.dxil`
// for 6.8, empty where nothing differs.

/// The shaders that write or move indirect draws, built once more with the
/// draws' bases in front (`majestix_core::backend::IndirectLayout`), to
/// `<name>` with `.based` before its stage.
const BASED: [Build; 2] = [
    variant("expand.comp", "compute", "expand.based.comp", &["DRAW_BASES"]),
    variant("compact.comp", "compute", "compact.based.comp", &["DRAW_BASES"]),
];

/// `<out_dir>/<name>.spv` as DXIL.
fn translate_for_dx12(out_dir: &str, build: &Build) {
    let name = build.out;
    let (words, stage) = spirv_of(out_dir, build);
    let dxil = majestix_hlsl::cli::Tools::default()
        .build(&words, stage, std::path::Path::new(out_dir), name)
        .unwrap_or_else(|e| panic!("{name} as DXIL: {e}"));
    let write = |suffix: &str, bytes: &[u8]| {
        std::fs::write(format!("{out_dir}/{name}.{suffix}"), bytes).expect("the DXIL written");
    };
    write("dxil", &dxil.floor);
    write("6_8.dxil", &dxil.draw_parameters.unwrap_or_default());
}

/// Every shader as DXIL.
fn dxil_shaders(out_dir: &str) {
    build_shaders(out_dir, false, &[]);
    for build in &BASED {
        compile_variant(
            &format!("../../shaders/{}", build.src),
            out_dir,
            build.stage,
            build.out,
            build.defines,
        );
    }
    let all: Vec<&Build> = SHADERS.iter().chain(&BASED).collect();
    translate_all(&all, |build| translate_for_dx12(out_dir, build));
}
