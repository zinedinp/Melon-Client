// What the DirectX features need of the machine that builds, told in one
// error before the first shader. Included from build scripts that build on
// majestix-hlsl with `cli`.

/// Whether `feature` (`directx11`, `directx12`) can be built here for a
/// Windows target; else cargo ends the build with why.
fn directx_tools(feature: &str) -> bool {
    const SDK: &str =
        "it comes with the Vulkan SDK (https://vulkan.lunarg.com/sdk/home): install it and set VULKAN_SDK, or put it on PATH";
    println!("cargo:rerun-if-changed=../../shaders/directx.rs");
    for name in ["VULKAN_SDK", "PATH"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let tools = majestix_hlsl::cli::Tools::default();
    let mut needed = vec![("spirv-cross", tools.spirv_cross)];
    if feature == "directx12" {
        needed.push(("dxc", tools.dxc));
    } else if !cfg!(windows) {
        println!(
            "cargo::error=the feature `{feature}` can only be built on Windows: its shaders need d3dcompiler_47.dll, a part of Windows. Build without it, `directx12` can be cross-built"
        );
        return false;
    }
    let mut found = true;
    for (name, path) in needed {
        // How it answers doesn't matter, only that it runs.
        if let Err(e) = Command::new(&path).arg("--help").output() {
            println!("cargo::error=the feature `{feature}` needs `{name}` ({e}): {SDK}");
            found = false;
        }
    }
    found
}
