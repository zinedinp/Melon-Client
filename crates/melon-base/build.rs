//! Builds the UI shaders with majestix-shader-build: to SPIR-V; with the
//! `opengl` feature also to GLSL for GL 3.3 and GLES 3.0; with `directx12`
//! on Windows also to DXIL; with `directx11` to DXBC.

use std::fmt::Write as _;
use std::path::Path;

#[cfg(any(feature = "directx11", feature = "directx12"))]
use majestix_shader_build::Api;
use majestix_shader_build::Stage::{Fragment, Vertex};
use majestix_shader_build::{Build, Depth, Glsl, Shaders, plain};

/// The UI's shaders.
const SHADERS: [Build; 3] = [
    plain("ui.vert", Vertex),
    plain("ui.frag", Fragment),
    plain("ui_glint.frag", Fragment),
];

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
    let shaders = Shaders {
        dir: "shaders",
        include_dirs: &[],
        out_dir: &out_dir,
    };
    let gl = std::env::var_os("CARGO_FEATURE_OPENGL").is_some();
    #[cfg(any(feature = "directx11", feature = "directx12"))]
    let directx = |api: Api, feature| {
        std::env::var_os("CARGO_CFG_WINDOWS").is_some() && api.require_tools(feature)
    };
    #[cfg(feature = "directx12")]
    let dx12 = directx(Api::Direct3D12, "directx12");
    #[cfg(feature = "directx11")]
    let dx11 = directx(Api::Direct3D11, "directx11");
    let built =
        |result: majestix_shader_build::Result<()>| result.unwrap_or_else(|e| panic!("{e}"));
    for build in &SHADERS {
        built(shaders.compile(build, &[]));
        if gl {
            // GL 3.3 core as `<name>.glsl`, GLES 3.0 as `<name>.es.glsl`.
            for glsl in [Glsl::Core330, Glsl::Es300] {
                built(shaders.glsl(build.out, glsl, Depth::ZeroToOne));
            }
        }
        #[cfg(feature = "directx12")]
        if dx12 {
            built(shaders.dxil(build));
        }
        #[cfg(feature = "directx11")]
        if dx11 {
            built(shaders.dxbc(build));
        }
    }
}
