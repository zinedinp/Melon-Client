# AGENTS.md

Instructions for coding agents (Claude, Codex and others) working on Melon. Humans are welcome to read along. If the user tells you something different from this file, do what the user says.

## What Melon is

Melon is a Minecraft Java Edition client written in Rust. The game version is in the `version` field of `Cargo.toml` (`+mc…`). It renders with Vulkan by default, and with OpenGL, Direct3D 12 and Direct3D 11 behind features. The integrated server is Pumpkin (our fork, branch `mod-zip`). The Melon launcher is a separate repository and shares `melon-base` with the client.

## Layout

| Where | What |
| :-- | :-- |
| `src/` | The binary: wires the crates together, game loop (`src/game`), startup (`src/app`) |
| `crates/melon-core` | The bottom: math, small utilities. Uses **no** other Melon crate |
| `crates/melon-base` | What client and launcher share: platform, accounts, folders, 2D base |
| `crates/melon-world` | World, blocks, models, entities, meshing. Knows no GPU |
| `crates/melon-gui` | Widgets, screens, HUD. Knows no GPU and no world logic |
| `crates/melon-render` | The renderer, generic over the graphics API (`Platform`, `majestix-core`) |
| `crates/melon-render-<api>` | Only the bring-up for one API: `vulkan`, `opengl`, `dx12`, `dx11`, `dxgi` |
| other `crates/melon-*` | One topic each: network, protocol, assets, audio, settings, input, mods, shader packs, services |

The layers point one way. The world and the GUI hand over data each frame, and the renderer draws it. A new world feature doesn't touch the GUI, a new menu doesn't touch the world, and neither touches the GPU. Game code in `src/game` talks to `ActiveRenderer` and `melon-render`, never to majestix directly. Dependencies between crates form no cycles. What both client and launcher need belongs in `melon-base`.

New code goes into the crate whose topic it is. If it fits none, ask before you create a new crate.

### Keep the client modular

The split into crates and layers is deliberate, and every change has to keep it intact:

- Don't reach across layers or around a crate's API to get something done quickly: no GPU types in `melon-world` or `melon-gui`, no game logic in `melon-render`, no client code in `melon-base` that the launcher can't use.
- Optional parts stay behind their Cargo features (`hdr`, `mods`, `opengl`, `directx12`, `directx11`). Code for a feature is gated with `#[cfg(feature = "...")]` and lives with that feature, not spread across unrelated modules.
- The client builds with its default features and without them (`--no-default-features`), and with each renderer feature on its own.
- Systems are built so that mods can extend them with data, not only with code. This applies to every system, for example GUIs, blocks, items, entities, creative tabs, materials, tags, sounds and shader packs:
  - A system is made of reusable building blocks (a widget, a block behaviour, a model, a sound event) that a data file can name and configure. Vanilla content uses the same path a mod does, so there is no special case for built-in content.
  - A new building block goes into the crate of its system as something reusable and describable by data, not hard-wired into one place as a one-off.
  - Code (a WASM module) is only needed for what data cannot express, such as reacting to an event or computing something only the server knows.
  - The host draws, plays and runs what the data describes, so it looks and works the same in every mod, follows the player's language, GUI scale and resource packs, and works on every platform.
  - Example, the GUI: a mod describes which of `melon-gui`'s parts (buttons, fields, slots, bars, texts) go where, and the host draws them and handles their input (see `melon-mods/src/panel`). A new kind of part becomes a widget in `melon-gui`, not code inside one screen.
- If a change only works by breaking this structure, stop and ask instead of working around it.

## Supported platforms

Currently supported, and none of them may break:

| Platform | Target |
| :-- | :-- |
| Linux x86_64 | `x86_64-unknown-linux-gnu` |
| Linux ARM64 | `aarch64-unknown-linux-gnu` |
| Windows x86_64 | `x86_64-pc-windows-msvc` (`x86_64-pc-windows-gnu` when cross-built from Linux) |

- Platform-specific code is gated with `#[cfg(...)]` and kept in the places meant for it (`melon-base`'s platform module, the `melon-render-<api>` crates), not scattered through game code.
- Every `#[cfg(windows)]` or `#[cfg(target_arch = ...)]` branch needs its counterpart, so the other platforms still compile and behave sensibly.
- Don't assume the host: no hard-coded path separators, line endings, `x86_64`-only intrinsics without a fallback, or Linux-only syscalls outside a `cfg`.
- When you touch platform-specific or architecture-specific code, check the other targets at least with `cargo check --target <target>` (or `cargo clippy`). If a target can't be checked on your machine, say so in your summary. Cross-checking Linux ARM64 needs an arm64 sysroot with ALSA's headers, `PKG_CONFIG_ALLOW_CROSS=1` and the arm64 `PKG_CONFIG_LIBDIR` (see `.cargo/config.toml`).

## Before you start

Look at the open pull requests and issues first (`gh pr list`, `gh issue list`, and `gh pr view` / `gh issue view` for the ones that touch your area):

- If someone already works on the same thing, or a PR already does it, say so instead of building it a second time.
- If an issue describes the bug or plans the feature, follow what it says, and mention it in your summary.
- If an open PR changes the files you need, point out the overlap before you start, so the two don't conflict.

## The three core rules

### 1. The renderer goes through majestix, no unsafe ash

Every GPU call goes through the safe majestix layers:

- `majestix-core` for the API-neutral descriptions and the backend traits;
- `majestix-vk`, `majestix-gl`, `majestix-dx12`, `majestix-dx11` and `majestix-dxgi` for the individual APIs.

Rules for working with them:

- No `ash::Device`, no `ash::Instance`, no raw Vulkan function pointers, no `unsafe` calls into ash. `ash::vk` may appear only as type names (formats, flags), where majestix itself hands those types over.
- `melon-render` stays API-neutral. Whatever concerns only one API belongs in the matching `melon-render-<api>` crate.
- If majestix lacks something (a function, an image view type, a flag), extend majestix itself (its own repository). Don't build an ash workaround in the client. If you're not supposed to touch majestix, write the gap into `TODO.md`, as it already does for the depth maps' mips.
- The same applies to the other in-house libraries next to it: `numerobis` (GPU info), `miraculix` (SIMD and casts), `automatix` (input) and `keinbonus` (HDR/colour).

### 2. No malloc where it isn't sensible

Hot paths allocate nothing once they reach a steady state. Hot means:

- per frame, per tick and per draw;
- per chunk mesh and per packet;
- per entity and per particle.

How to keep these paths allocation-free:

- Reuse buffers. A `Vec` kept as a field and emptied with `clear()` keeps its capacity. The `scratch` fields in `src/game/gizmos.rs` are examples.
- Use `Vec::with_capacity` when the size is known. Small fixed sets go into arrays on the stack.
- Take parameters as `&str` and `&[T]` instead of `String` and `Vec<T>`. Pass iterators on instead of gathering them with `collect()` first.
- No `format!`, `to_string()` or `Box<dyn …>` per element in hot paths.
- In hot paths, use `FxHashMap`/`FxHashSet` (`rustc-hash`) instead of the std hasher, reserved up front where possible.

Allocating is fine while loading and starting up, for rare events, and in the UI when something changes. F3 shows the heap per side, game and server (`crates/melon-base/src/heap.rs`). Use it to check that a hot path doesn't grow.

No GC-style memory fixes: no `malloc_trim`, no sweeps, no defragmenting. Memory is fixed at the source, through ownership and layout.

### 3. No copying where it isn't needed

- Borrow instead of cloning. A `.clone()` that exists only to quiet the borrow checker means the structure is wrong, so restructure it.
- Move ownership, or use `std::mem::take` or `std::mem::swap`, instead of copying and then clearing.
- No `.to_vec()`, `.to_owned()` or `.to_string()` just to pass something on. Use `Cow` when a value is sometimes owned and sometimes borrowed.
- Immutable data that several places need is shared through an `Arc`, instead of each holding a deep copy.
- Pass large structs by reference.
- Write GPU data straight into majestix's mapped memory (mapped rings), not into a `Vec` first and then copy. Vertex and draw structs are `#[repr(C)]` and `Pod` and are viewed as bytes, not serialized. See `crates/melon-world/src/mesh.rs`.

## No unintended behaviour, everything comes to an end

Code does what it is meant to do, and nothing else:

- No hidden side effects. A function does what its name and doc comment say. Reading something doesn't change it, and a getter doesn't load, write or start anything.
- No silent fallbacks that hide a bug. An error is returned or logged where it happens, not swallowed with `let _ =`, `.ok()` or `unwrap_or_default()` unless losing it is really fine and a comment says why.
- No panics on input from outside: files, packets, mods, servers, the user. `unwrap()` and `expect()` only where the invariant is proven, with the reason in the `expect` message. No undefined behaviour, no data races.
- Edge cases are handled on purpose: empty, zero, maximum, missing, duplicate, and out of order.

Everything that starts must come to an end:

- Every loop has a clear end. A loop that waits for something has a way out: a timeout, a stop signal, or a limit.
- Network requests and waits on other threads or processes have a timeout. Retries are capped, with a backoff. Recursion has a depth limit.
- Threads, tasks and child processes are stopped and joined when their owner goes away, with no orphans. Channels close so receivers end.
- Files, GPU objects and other resources are released through ownership (`Drop`), on success and on error. Temporary files and folders are removed.
- The game exits cleanly from every state: menus, loading, in a world, while connecting or downloading.
- Caches and queues are bounded. Nothing grows forever while the game runs.

## Further rules from the codebase

### unsafe

`unsafe` only where there is no other way: FFI, platform APIs, `Pod` impls. Every `unsafe {}` gets a `// SAFETY:` comment that says why it holds, or the `undocumented_unsafe_blocks` lint warns. Outside `melon-base` there are only a handful of `unsafe` today, and it should stay that way.

A `Pod` impl needs a compile-time size check right before it:

```rust
const _: () = assert!(std::mem::size_of::<WorldVertex>() == 28);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for WorldVertex {}
```

### SIMD

SIMD goes through `miraculix`. That way one binary gets the most out of every CPU: `melon_core::math::simd::init` probes the CPU once at startup, and every kernel then picks its tier with `simd::tier()` or `simd::byte_tier()`, which only loads a cached value.

- No raw intrinsics (`std::arch`, `core::arch`), no hand-written `is_x86_feature_detected!`, and no `-C target-cpu=native` or extra `target-feature` flags for speed. The binary has to run on every CPU of a supported platform, the oldest included, and use the newer instructions where they exist.
- A kernel is written once against its family's trait (`Bytes` or the float tier) and takes the `miraculix` token that proves the instructions exist. Its `x86_64` `target_feature` bodies go in the `x86/` folder beside it, its AArch64 parts in `aarch64/`. Look at `melon-world/src/section_decode.rs` as the example.
- Every kernel keeps a scalar version next to it. The scalar code is the reference: each tier must give exactly the same result, and the tests run every tier this CPU has (`Tier::available()`).
- `x86_64` has tiers up to AVX-512, AArch64 uses Neon (its baseline), and other CPUs run the scalar code. The `MELON_SIMD` environment variable caps the tier, for testing and benchmarking a lower one.
- If `miraculix` lacks an operation, add it to `miraculix` instead of writing the intrinsic in the client.

### Enums and macros

Prefer a clear structure of enums and macros:

- **Enums for a fixed set of cases.** Model the cases as an enum and `match` on it exhaustively, with no `_ =>` catch-all, so a new case makes the compiler point at every place that must handle it. Don't use bools, magic numbers, strings or `Box<dyn Trait>` for this. A variant carries the data that belongs to it, as `Tier::Avx2(token)` carries the proof that AVX2 exists. `#[cfg]` goes on the variant and its match arm, not around whole functions.
- **Macros for repetition.** When the same shape repeats (one body per SIMD tier, a table of textures or states, one impl per type), write it once with `macro_rules!` or a `miraculix` kernel macro (`miraculix::avx_fn!`) instead of copying it. Examples are `state_bits!` in `melon-world/src/block/state_flags.rs` and `clothes!` in `melon-world/src/entity/mobs/villager.rs`.
- Keep macros small, local and readable: a macro generates the repeated parts, and the logic stays in ordinary functions it calls. Give each one a doc comment saying what it builds. No macro where a plain function or generic does the job.

### Casts

Numbers are converted with `miraculix::cast::Cast`: `wrapping_as::<T>()`, `saturating_as::<T>()` or `checked_as::<T>()`, so the code says what should happen on overflow. New code uses no `as` between numeric types.

### Visibility and lints

- `pub` only when another crate needs it, otherwise `pub(crate)`. The `unreachable_pub` lint is on.
- The binary has `clippy::pedantic` on. Fix lints rather than silencing them. When an exception really is needed, keep it narrow with `#[expect(…, reason = "…")]`, as in `crates/melon-world/src/entity/movement/mover.rs`.

### Files and modules

- **No huge files.** Aim for at most about 800 lines per file. From about 1000 lines on, a file becomes a module folder (`foo/mod.rs` plus parts by topic).
- Today's files over 1500 lines are legacy: don't let them grow further, and split them when you rework them substantially. Examples are `vk_check.rs`, `level_meshes.rs`, `entities.rs` and `entity/mobs/mod.rs`.
- Large test blocks go into their own `tests.rs` next to the module, as in `crates/melon-world/src/entity/tracker/tests.rs`.
- A module has one topic and is named after what it does. Every file starts with a `//!` comment that says what it holds.
- No catch-all files like `utils.rs` or `helpers.rs` for unrelated things.
- No duplicate code. Before you write a function, search the codebase for similar ones (`grep` for the names, the types it takes, the vanilla method it matches). If one exists, use it. If several do nearly the same thing, including the one you are about to write, merge them into one helper and switch the callers to it.
- Such a helper belongs in the module or crate that all its users already depend on, named after what it does (not `utils.rs`). It gets a doc comment and a test.

### Dependencies

- New crates go into `[workspace.dependencies]` in the root `Cargo.toml`, with a comment saying what they are for. The crates use them with `.workspace = true`.
- `default-features = false`, and only the features that are needed.
- First check whether an existing dependency or one of the in-house libraries already does the job.

### Comments and names

- Code, comments and doc comments are in English and ASCII only: no `…`, no typographic quotes or dashes, no umlauts. The notes in `notes/` are in German. `notes/Architektur.md` is outdated (it still describes ash): the code is what counts.
- Doc comments say what something is and does, not how it came about. No comments that merely retell the code.
- Code that matches vanilla behaviour names the vanilla class or method so it can be looked up (``vanilla `CubeMap` ``).
- Test names describe the behaviour as a sentence: `a_stepped_move_goes_through_its_steps`, not `test_move_2`.

### Logging

- Log with `melon_base::warn!` and `melon_base::info!`. They tag each line with its module, are filtered by `MELON_LOG` (for example `MELON_LOG=-gui::text`), are limited per call site so a hot path can't flood the log, and go to `game.log` as well.
- No `println!` or `eprintln!` in game code. They are fine in tests, examples and tools.
- A warning says what went wrong and with what (the file, the pack, the id), so it can be acted on without a debugger.

### Errors

- `anyhow` where an error is only passed up and shown. A typed error `enum` where the caller has to tell cases apart, as in `melon-services`.
- Public functions that return a `Result` have an `# Errors` section in their doc comment that says when they fail.
- Add context to errors on the way up (`.context("reading the server list")`), so the message says what was being done.

### Threads

- Threads are started with `std::thread::Builder::new().name("...")`, so they can be told apart in profilers, crash reports and the heap counter. Their names are short and lowercase (`"sound-stream"`, `"shaderpack"`).
- Every thread has an owner that stops and joins it (see "everything comes to an end").
- The frame's thread does only the frame's work. Loading, decoding, downloads and other slow work run on worker threads and hand their result back over a channel.

### Files on disk

- Files the game keeps are written atomically: to a temporary file beside the target, then renamed over it, so a crash mid-write leaves the old file and never half of the new one. For small JSON files use `melon_base::json_file::save`. Files that hold secrets (accounts, tokens) are written owner-only (`save_private` inside `melon-base`).
- Reading tolerates a missing or broken file: the game starts with defaults and warns, it doesn't fail.

### Shaders

There are three kinds of shaders, and each has its own path.

**Melon's own shaders** (the world, sky, particles, culling, HDR output, UI):

- The sources are GLSL in `shaders/`: one file per stage (`.vert`, `.frag`, `.comp`), with shared code in `.glsl` includes (`shaders/hdr/` for the HDR output, `crates/melon-base/shaders/` for the UI). There is one source for every API. Never write a per-API copy of a shader.
- The build fragments in `shaders/*.rs` are pulled into the backend crates' `build.rs` with `include!`. They hold only Melon's lists; the steps themselves (glslc, spirv-val, SPIRV-Cross, DXC) are `majestix-shader-build`'s, shared with majestix' own crates:
  1. `spirv.rs`: `glslc` compiles each shader to SPIR-V for Vulkan 1.0, and `spirv-val` checks it. Vulkan uses this SPIR-V as it is.
  2. `glsl.rs` (OpenGL): built again with `MELON_GL_FLOOR`, renamed the way majestix-gl binds, and turned into GLSL 330 by `spirv-cross`. Vertex shaders come twice, for depth zero to one and for GL's -1 to 1.
  3. `dxil.rs` (Direct3D 12): SPIRV-Cross and DXC through majestix-hlsl, to DXIL for shader model 6.0 and 6.8.
  4. `dxbc.rs` (Direct3D 11): SPIRV-Cross and Windows' own compiler, to DXBC for shader model 5.0.
- Adding a shader:
  - Put the file in `shaders/` and give it an entry in `SHADERS` in `shaders/spirv.rs`. Use `plain`, use `variant` for a build with defines, and wrap it in `fast(...)` if it can't run on the GL floor. A new include goes into `INCLUDES`.
  - Add the matching variant to the `Shader` enum in `crates/melon-render/src/shaders.rs`. The renderer asks for its code with `Platform::shader`, and each backend gives its own form.
- Variants are made with defines (`variant(..., &["DEFINE"])`), not with copied files.
- What the GL floor can run: no compute, no storage buffer read in a vertex shader, and no HDR output. A shader that needs more is `fast` and needs a path on the floor without it.
- The build needs `glslc` and `spirv-val` on `PATH`. The Direct3D builds also need `spirv-cross` and DXC from the Vulkan SDK.

**Resource pack shaders** (vanilla's GLSL: core shaders, GUI and post chains):

- They are read and compiled the way vanilla's `GlslCompiler` does it (`crates/melon-assets/src/assets/shaders.rs`).
- `Platform::pack_source` builds them for the API in use.

**Shader packs** (OptiFine/Iris format):

- `melon-shaderpack` reads them from a folder or zip, preprocesses them, and translates the packs' OpenGL GLSL to Vulkan GLSL 450 (`optifine/translate.rs`). shaderc then compiles that at runtime to SPIR-V for Vulkan 1.0.
- Compiled packs are cached on disk, keyed by a hash of the pack's files and its option values (`cache.rs`), so loading again skips the translation.
- `Platform::pack_shader` takes the SPIR-V. Vulkan uses it directly. Direct3D translates it again (`TRANSLATES_PACKS`, `translate_ahead` on worker threads). OpenGL doesn't draw packs yet.
- A pack that doesn't compile is reported (`report.rs`) and must not crash the game.
- This code is written from the format's public documentation and the GLSL specification, not from any loader's code. Don't copy Iris or OptiFine code, for the same reason no Java code goes in.

After any shader change, run the GPU tests (below) on every backend you can.

### GPU tests

- Renderer changes are tested on a real device with the validation layers on (`melon_base::gfx::vulkan::check`: `validated_instance`, `assert_clean`). A test passes only when the layers report no messages.
- GPU tests take `check::serial()` so they don't run on the device at the same time. Shared test bodies live in `crates/melon-render/tests/` and run against every backend.

### Debug switches

- Switches for debugging and testing are environment variables named `MELON_*` (`MELON_LOG`, `MELON_SIMD`, `MELON_NO_MULTIDRAW`, ...). A new one is documented in the doc comment of the module that reads it, and the game behaves normally when it isn't set.
- No debug behaviour that is on by default, and no leftover debug output.

### Vanilla parity

Game behaviour is measured against vanilla, not against "looks plausible". Work from the decompiled vanilla source of the target version (the 26.x jars ship unobfuscated, so a plain decompile is readable), not from memory or the wiki. Game data (blocks, items, tags, sounds) comes from `pumpkin-data` and the assets, not as hard-coded copies.

The goal is the same behaviour, not a translation of the Java code:

- No Java code goes into the codebase: not pasted, not in comments, not in docs or tests. That includes decompiled snippets and line-by-line ports.
- Read the vanilla source to understand what happens (results, order, side effects, rounding, timing), then write it the way it fits Melon: Rust idioms, our data layout, our crates, our SIMD and allocation rules. Vanilla's class structure, inheritance and getters are not a template.
- A comment may name the vanilla class or method for reference (``vanilla `CubeMap` ``) and say in your own words what behaviour is matched. It doesn't quote the Java.
- Check parity by behaviour: tests that compare results and order with what vanilla does, not by how similar the code looks.

### Text and languages

Text the user sees comes from `lang/*.json`, not from strings in the code. German (`de_de`) and English (`en_us`) are the only supported languages for now, and every new key goes into both.

In the launcher, the text is ASCII plus the letters a language needs, such as `ä ö ü ß` in German. No other characters: the launcher's font has no `…`, typographic quotes or dashes, so write `...`, `"` and `-`. The launcher's keys stay sorted alphabetically.

### TODOs

- `TODO.md` holds **only open items**. Delete what is done; don't tick it off.
- Small open spots stay in the code as `// TODO(<area>): …` (`perf`, `parity`, `mods`, `macos`, …), right next to what they are about.

## Building and checking

- Build: `cargo build --profile fast`, not the dev profile.
- Tests: `nice -n 19 ionice -c3 cargo test --profile fast`, so the machine stays usable.
- Tests that need the network, a GPU or a lot of time carry `#[ignore = "<reason>"]` and are run on purpose with `--ignored`.
- Benchmarks run under heavy load with the real Fabulous preset. A regression only counts as one when it lies beyond a single run's noise.
- **A task is only done when `cargo fmt --check` and `cargo clippy --all-targets` are clean in every repo you touched.** That includes the launcher and majestix if you changed something there. The launcher has no `fast` profile: build it with `cargo … --offline`.
- A new test must be able to fail. Check this by briefly undoing the change.

## Git

- When you finish a task, stage your changes with `git add`, only the files you changed, not the whole tree. Don't commit and don't push unless the user asks.
- Then ask the user to read through the staged changes (`git diff --cached`) before committing. Give a short list of what changed and where, so the review is easy to start.
- Don't discard other people's changes in the working tree.
