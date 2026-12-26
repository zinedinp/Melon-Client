# Melon

Melon is a Rust rewrite of Minecraft: Java Edition, with [PumpkinMC](https://pumpkinmc.org/) as its backend.

- Website: <https://elbengeist.moe/melonmc/index.html>
- Install (launcher): <https://elbengeist.moe/melonmc/install.html>
- Discord: <https://discord.gg/xS4E9DeWqD>

## Building

On every system you need Rust 1.100 or newer from [rustup](https://rustup.rs/) (`rustup update`) and a GPU whose driver supports Vulkan 1.0 or newer.
The build compiles the shaders with `glslc` and checks them with `spirv-val`, so both must be on `PATH`.
The game links the shaderc library.

### Windows

1. Install the [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the "Desktop development with C++" workload. rustup's default `x86_64-pc-windows-msvc` toolchain uses them.
2. Install the [Vulkan SDK](https://vulkan.lunarg.com/sdk/home#windows). Its installer sets `VULKAN_SDK` and puts `glslc` and `spirv-val` on `PATH`; shaderc is found through `VULKAN_SDK`. With the features `directx12` and `directx11`, their shaders are built with its `spirv-cross` and `dxc` (DirectX 12) or Windows' own `d3dcompiler_47.dll` (DirectX 11).
3. Open a new terminal, so the new `PATH` applies.

### Linux

Install a C toolchain, `lld` (the Linux linker in `.cargo/config.toml`), the shader tools and shaderc, the Vulkan loader, and ALSA's headers for sound.

Debian / Ubuntu:

```sh
sudo apt install build-essential pkg-config lld glslc spirv-tools libshaderc-dev libvulkan-dev libasound2-dev
```

Arch:

```sh
sudo pacman -S base-devel lld shaderc spirv-tools vulkan-icd-loader alsa-lib
```

Your GPU's Vulkan driver must be installed as well, for example `mesa-vulkan-drivers` (Debian / Ubuntu) or `vulkan-radeon` / `vulkan-intel` (Arch).
The [Vulkan SDK](https://vulkan.lunarg.com/sdk/home#linux) works instead of the distribution's packages if `VULKAN_SDK` is set.

### Build and run

```sh
cargo build --release
cargo run --release
```

`cargo build --profile fast` builds faster and runs almost as fast as `--release`.
The game is `target/release/melon.exe` on Windows, `target/release/melon` on Linux.
On Linux, `packaging/install.sh` adds a desktop entry and the icon for it.

The game reads the vanilla assets that the launcher downloads.
- Install Melon once from the [install page](https://elbengeist.moe/melonmc/install.html), or put a prepared `assets/` folder next to the checkout.

Other commands:

```sh
cargo test --profile fast                   # tests
cargo run --release -- --join <address>     # connect to a server straight away
cargo run --release -- --bench              # benchmark, results in target/melon-bench/
```

### Graphics API

`--api vulkan`, `--api directx12`, `--api directx11` or `--api opengl` picks one; without
it Vulkan is tried first, then the others. `--apis` lists what a build has: by
default Vulkan only, the others are features. DirectX can be picked on Windows only; for
other systems a build with these features ends with an error. `directx11` has to be built on Windows as
well, `directx12` can be cross-built with the Vulkan SDK's `dxc` and `spirv-cross`.

```sh
cargo run --release --features directx12,directx11 -- --api directx12
```

DirectX 11 is for GPUs with neither Vulkan nor DirectX 12. It draws the terrain
section by section, without the multi-draws and the GPU culling of the others.

On DirectX, shader packs and resource packs' shaders are translated while the
game runs. That needs `spirv-cross-c-shared.dll` beside `melon.exe`, for
DirectX 12 `dxcompiler.dll` as well, or an installed Vulkan SDK.

### Graphics switches

For a driver that misbehaves. Each flag (or its variable) is set at start; the
launcher's driver menu passes the same flags.

| Flag | Variable | What |
|---|---|---|
| `--gpu <index or name>` | `MELON_GPU` | Which GPU to use |
| `--vulkan-version 1.0` | `MELON_VULKAN` | The newest Vulkan version asked for |
| `--gl-floor` | `MELON_GL=3.3` | OpenGL 3.3 core only (with `--features opengl`) |
| `--dx-floor` | `MELON_DX=11_0` | Direct3D 12 with feature level 11_0 only (Windows) |
| `--occlusion` | `MELON_OCCLUSION=1` | Occlusion culling, off by default |
| `--disable multi-draw` | `MELON_NO_MULTIDRAW` | No multi-draws or GPU draw count |
| `--disable expand` | `MELON_NO_EXPAND=1` | Terrain not expanded on the GPU |
| `--disable compact-water` | `MELON_NO_COMPACT_WATER=1` | Translucent terrain not as compact quads |
| `--disable robust-buffers` | `MELON_NO_ROBUST_BUFFERS` | No robust buffer access |
| `--disable direct-upload` | `MELON_NO_DIRECT_UPLOAD` | No uploads straight into VRAM through the BAR |

`--disable` takes several, comma-separated. All of them are in
`crates/melon-base/src/gfx/switches.rs`.

## Structure

| Path | What |
|---|---|
| `src/main.rs` | Entry point: command line, assets, then the game |
| `src/app/` | Window, frame loop, input, settings, benchmark |
| `src/game/` | A joined world: ticking, entities, culling, meshes, the scene each frame |
| `crates/melon-core` | Shared basics (math, SIMD, instances) that use no other Melon crate |
| `crates/melon-base` | What client and launcher share: platform, accounts, Vulkan setup |
| `crates/melon-protocol` | Packet framing, compression, encryption, text components |
| `crates/melon-net` | Login, play session, server list ping, LAN |
| `crates/melon-world` | Chunks, blocks and models, entities, inventories, terrain meshing |
| `crates/melon-render` | Renderer, generic over the graphics API (`Platform`): pipelines, terrain draws, post effects |
| `crates/melon-render-vulkan` | The renderer on Vulkan: bring-up (numerobis, majestix-vk) |
| `crates/melon-render-dx12` | The renderer on Direct3D 12 (Windows): bring-up (majestix-dx12), its DXIL shaders |
| `crates/melon-render-dx11` | The renderer on Direct3D 11 (Windows): bring-up (majestix-dx11), its DXBC shaders |
| `crates/melon-render-dxgi` | What both share: HDR output through DXGI, GPU timer, the packs' translated shaders |
| `crates/melon-render-opengl` | The renderer on OpenGL 3.3+ / GLES 3.0+: the glutin context |
| `crates/melon-gui` | Widgets, screens, HUD, text |
| `crates/melon-assets` | Assets, resource packs, languages |
| `crates/melon-audio` | Sound |
| `crates/melon-settings` | Options and other files kept between runs |
| `crates/melon-input` | Key bindings and input options (vanilla `KeyMapping`) |
| `crates/melon-mods` | Zip mods' client modules (WASM and native): runtime, host interfaces, panels |
| `crates/melon-services` | Mojang services: profile keys, block list, reports, friends |
| `crates/melon-shaderpack` | OptiFine/Iris shader packs: reading, preprocessing, compiling |
| `shaders/` | GLSL shaders, compiled to SPIR-V at build time |
| `examples/` | Benchmarks and tools (`cargo run --release --example <name>`) |
| `packaging/` | Icons and the Linux desktop entry (`packaging/install.sh`) |

`TODO.md` lists what is open.
