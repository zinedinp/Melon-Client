//! Compiles the UI shaders to SPIR-V with `glslc`; with the `opengl`
//! feature also to GLSL for GL 3.3 and GLES 3.0, by SPIRV-Cross from that
//! SPIR-V once named as majestix-gl binds (`majestix_core::translate`).

use std::path::Path;
use std::process::Command;

/// `shaders/<name>` compiled to `<out_dir>/<name>.spv` and checked with `spirv-val`.
fn compile_shader(name: &str, out_dir: &str, stage: &str) {
    let src = Path::new("shaders").join(name);
    let out_path = format!("{out_dir}/{name}.spv");
    let status = Command::new("glslc")
        // SPIR-V 1.0: every Vulkan version from 1.0 on takes it.
        .arg("--target-env=vulkan1.0")
        .arg(format!("-fshader-stage={stage}"))
        .arg(&src)
        .arg("-o")
        .arg(&out_path)
        .status()
        .unwrap_or_else(|e| panic!("failed to run glslc (is it installed?): {e}"));
    assert!(
        status.success(),
        "glslc failed to compile {}",
        src.display()
    );
    let status = Command::new("spirv-val")
        .arg("--target-env")
        .arg("vulkan1.0")
        .arg(&out_path)
        .status()
        .unwrap_or_else(|e| panic!("failed to run spirv-val (is it installed?): {e}"));
    assert!(status.success(), "spirv-val rejected {out_path}");
    println!("cargo:rerun-if-changed={}", src.display());
}

/// `<out_dir>/<name>.spv` as GLSL: `<name>.glsl` (GL 3.3 core) and
/// `<name>.es.glsl` (GLES 3.0).
fn translate_for_gl(name: &str, out_dir: &str) {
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
    for (version, es, suffix) in [("330", false, "glsl"), ("300", true, "es.glsl")] {
        let out = format!("{out_dir}/{name}.{suffix}");
        let status = Command::new("spirv-cross")
            .arg(&named_path)
            .args(["--version", version])
            .arg(if es { "--es" } else { "--no-es" })
            .arg("--glsl-emit-push-constant-as-ubo")
            .arg("--no-420pack-extension")
            .arg("--output")
            .arg(&out)
            .status()
            .unwrap_or_else(|e| panic!("failed to run spirv-cross (is it installed?): {e}"));
        assert!(status.success(), "spirv-cross failed on {name} for {version}");
    }
}

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-env-changed=MELON_MS_CLIENT_ID");
    // The triple this is built for: a `--target` build's binaries sit in
    // `target/<triple>/<profile>/` (`prepare::binaries`).
    let target = std::env::var("TARGET").unwrap();
    println!("cargo:rustc-env=MELON_TARGET={target}");
    println!("cargo:rerun-if-changed=shaders/glint.glsl");
    let gl = std::env::var_os("CARGO_FEATURE_OPENGL").is_some();
    for (name, stage) in [
        ("ui.vert", "vertex"),
        ("ui.frag", "fragment"),
        ("ui_glint.frag", "fragment"),
    ] {
        compile_shader(name, &out_dir, stage);
        if gl {
            translate_for_gl(name, &out_dir);
        }
    }
}
