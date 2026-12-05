// Melon's shaders as GLSL 330 for the GL floor, into `OUT_DIR`: built to
// SPIR-V with `MELON_GL_FLOOR` (`spirv.rs`, included before this), named as
// majestix-gl binds (`majestix_core::translate::rename`), then the Vulkan
// SDK's `spirv-cross`. A vertex shader comes twice: `<name>.glsl` where
// `glClipControl` makes depth zero to one, `<name>.fixup.glsl` mapping it
// to GL's -1 to 1 elsewhere. The crate including it builds on majestix-core.

/// `<out_dir>/<name>.spv` as GLSL 330, `fixup`: depth mapped to -1 to 1.
fn translate_for_gl(out_dir: &str, name: &str, fixup: bool) {
    let spv = std::fs::read(format!("{out_dir}/{name}.spv")).expect("the SPIR-V just compiled");
    let words: Vec<u32> = spv
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&w| u32::from_le_bytes(w))
        .collect();
    let named = majestix_core::translate::rename(&words);
    let named_path = format!("{out_dir}/{name}.named.spv");
    let bytes: Vec<u8> = named.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(&named_path, bytes).expect("the named SPIR-V written");
    let out = format!("{out_dir}/{name}{}.glsl", if fixup { ".fixup" } else { "" });
    let status = Command::new("spirv-cross")
        .arg(&named_path)
        .args(["--version", "330", "--no-es"])
        .arg("--glsl-emit-push-constant-as-ubo")
        .arg("--no-420pack-extension")
        .args(fixup.then_some("--fixup-clipspace"))
        .arg("--output")
        .arg(&out)
        .status()
        .unwrap_or_else(|e| panic!("failed to run spirv-cross (is it installed?): {e}"));
    assert!(status.success(), "spirv-cross failed on {name}");
}

/// The floor's shaders as GLSL, vertex shaders in both depth conventions.
fn glsl_shaders(out_dir: &str) {
    build_shaders(out_dir, true, &["MELON_GL_FLOOR"]);
    for build in SHADERS.iter().filter(|b| b.floor) {
        translate_for_gl(out_dir, build.out, false);
        if build.stage == "vertex" {
            translate_for_gl(out_dir, build.out, true);
        }
    }
}
