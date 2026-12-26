//! Compiles the UI shaders to SPIR-V with `glslc`; with the `opengl`
//! feature also to GLSL for GL 3.3 and GLES 3.0, by SPIRV-Cross from that
//! SPIR-V once named as majestix-gl binds (`majestix_core::translate`); with
//! `directx12` on Windows also to DXIL, by SPIRV-Cross and DXC; with
//! `directx11` to DXBC, by SPIRV-Cross and Windows' own compiler.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

#[cfg(any(feature = "directx11", feature = "directx12"))]
include!("../../shaders/directx.rs");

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

/// `<out_dir>/<name>.spv`'s words.
fn words(name: &str, out_dir: &str) -> Vec<u32> {
    let spv = std::fs::read(format!("{out_dir}/{name}.spv")).expect("the SPIR-V just compiled");
    spv.as_chunks::<4>()
        .0
        .iter()
        .map(|&w| u32::from_le_bytes(w))
        .collect()
}

/// `stage` as majestix-hlsl names it.
#[cfg(any(feature = "directx11", feature = "directx12"))]
fn hlsl_stage(stage: &str) -> majestix_hlsl::Stage {
    if stage == "vertex" {
        majestix_hlsl::Stage::Vertex
    } else {
        majestix_hlsl::Stage::Fragment
    }
}

/// `<out_dir>/<name>.spv` for shader model 5.0, as `<name>.dxbc`.
#[cfg(feature = "directx11")]
fn translate_for_dx11(name: &str, stage: &str, out_dir: &str) {
    let flat = majestix_hlsl::cli::Tools::default()
        .build_flat(
            &words(name, out_dir),
            hlsl_stage(stage),
            Path::new(out_dir),
            name,
        )
        .unwrap_or_else(|e| panic!("{name} as DXBC: {e}"));
    std::fs::write(format!("{out_dir}/{name}.dxbc"), flat.seal()).expect("the DXBC written");
}

/// `<out_dir>/<name>.spv` as DXIL: `<name>.dxil` for shader model 6.0 and
/// `<name>.6_8.dxil` for 6.8, empty where nothing differs.
#[cfg(feature = "directx12")]
fn translate_for_dx12(name: &str, stage: &str, out_dir: &str) {
    let built = majestix_hlsl::cli::Tools::default()
        .build(
            &words(name, out_dir),
            hlsl_stage(stage),
            Path::new(out_dir),
            name,
        )
        .unwrap_or_else(|e| panic!("{name} as DXIL: {e}"));
    let write = |suffix: &str, bytes: &[u8]| {
        std::fs::write(format!("{out_dir}/{name}.{suffix}"), bytes).expect("the DXIL written");
    };
    write("dxil", &built.floor);
    write("6_8.dxil", &built.draw_parameters.unwrap_or_default());
}

/// `<out_dir>/<name>.spv` as GLSL: `<name>.glsl` (GL 3.3 core) and
/// `<name>.es.glsl` (GLES 3.0).
fn translate_for_gl(name: &str, out_dir: &str) {
    let words = words(name, out_dir);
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
        assert!(
            status.success(),
            "spirv-cross failed on {name} for {version}"
        );
    }
}

/// Every file under `assets/controller/` as `(path, bytes)` in
/// `<out_dir>/glyph_files.rs`, for `glyphs` to embed.
fn embed_glyphs(out_dir: &str) {
    fn walk(dir: &Path, files: &mut Vec<String>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .expect("assets/controller is readable")
            .map(|e| e.expect("a directory entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, files);
            } else {
                files.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let root = Path::new("assets/controller");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut files = Vec::new();
    walk(root, &mut files);
    let mut out = String::from("&[\n");
    for file in &files {
        let name = file.strip_prefix("assets/controller/").unwrap_or(file);
        let _ = writeln!(
            out,
            "    ({name:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{file}\"))),"
        );
    }
    out += "]\n";
    std::fs::write(format!("{out_dir}/glyph_files.rs"), out).expect("OUT_DIR is writable");
}

fn main() {
    let out_dir = std::env::var("OUT_DIR").unwrap();
    if std::env::var_os("CARGO_FEATURE_GLYPHS").is_some() {
        embed_glyphs(&out_dir);
    }
    println!("cargo:rerun-if-env-changed=MELON_MS_CLIENT_ID");
    // The triple this is built for: a `--target` build's binaries sit in
    // `target/<triple>/<profile>/` (`prepare::binaries`).
    let target = std::env::var("TARGET").unwrap();
    println!("cargo:rustc-env=MELON_TARGET={target}");
    println!("cargo:rerun-if-changed=shaders/glint.glsl");
    let gl = std::env::var_os("CARGO_FEATURE_OPENGL").is_some();
    #[cfg(any(feature = "directx11", feature = "directx12"))]
    let directx =
        |feature| std::env::var_os("CARGO_CFG_WINDOWS").is_some() && directx_tools(feature);
    #[cfg(feature = "directx12")]
    let dx12 = directx("directx12");
    #[cfg(feature = "directx11")]
    let dx11 = directx("directx11");
    for (name, stage) in [
        ("ui.vert", "vertex"),
        ("ui.frag", "fragment"),
        ("ui_glint.frag", "fragment"),
    ] {
        compile_shader(name, &out_dir, stage);
        if gl {
            translate_for_gl(name, &out_dir);
        }
        #[cfg(feature = "directx12")]
        if dx12 {
            translate_for_dx12(name, stage, &out_dir);
        }
        #[cfg(feature = "directx11")]
        if dx11 {
            translate_for_dx11(name, stage, &out_dir);
        }
    }
}
