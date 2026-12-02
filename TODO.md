# TODO

What is open, per crate. Smaller spots stay in the code as
`// TODO(<area>): …` (`perf`, `parity`, `mods`, `macos`, …), next to what
they are about; this file holds the plans that span modules or crates.
How the shader packs work is in `notes/post-and-shaderpacks.md`.

Melon is on majestix-vk 0.4.5 and numerobis 0.8.0, and on Pumpkin's
`mod-zip` branch (`cargo update -p pumpkin-config` follows it).

**Next:** the shader packs' shadow pass gaps (below), then the draws a
pack doesn't see yet.

## melon (the client)

### Shader packs

OptiFine/Iris packs run (Bliss, BSL, Complementary, Sildur's, Kuda tried):
the translator, the cache, Melon Settings, the loading bar, the
full-screen passes, the gbuffers on every terrain path, the shadow pass,
custom textures and shaders.properties' switches (`clouds`, `blend.*`,
`alphaTest.*`, `sun`/`moon`/`stars`, `vignette`, `underwaterOverlay`,
`rain.depth`, the `shadow*` ones, `separateAo`, `oldLighting`,
`oldHandLight`) are in (`pack/`). A Melon
shader type (with hardware ray tracing) comes after.

- **Uniforms that read zero** (logged once per pack, "uniforms read
  zero"): the `dh*` ones, Iris's `currentRenderedItemId` (items, armour
  and block items as they draw), `biome_category` with `CAT_*` (vanilla
  has no categories since 1.19: a table from the biome tags). Sildur's
  `isNether` and Complementary's `velocity` are declared but not
  standard (neither set nor read).
  `atlasSize` is the bound texture's size on the terrain, crumbling and
  particle draws, 0 on the others: an entity or the hand drawing from
  the block atlas (item entities, held blocks) reads 0 where Iris gives
  the atlas.
  The biome ids follow vanilla's `Biomes` order of 26.3
  (`melon-shaderpack/src/biomes.rs`); Bliss writes the numbers of an
  older list (dark forest 11 is dappled forest now), so its swamp and
  mangrove match, its dark forest, jungle and snow storm ids don't.
- **shaders.properties switches** not read: `beacon.beam.depth`,
  `separateEntityDraws` (Bliss), `frustum.culling` (BSL turns it off),
  `shadow.culling`, `particles.ordering`, `dynamicHandLight`. Taken in
  part:
  - `alphaTest.*` only as `GREATER`/`GEQUAL` or off (the pipelines' alpha
    test is a `>` against a specialization constant); without one the
    test is vanilla's per category (0.1 where it cuts out);
  - `shadowPlayer` keeps every player in the shadow pass, Iris only the
    local one.
- **The shadow pass** (`pack/shadow.rs`) leaves out:
  - the translucent terrain on the compact multi-draw path (water casts
    no shadow there; its draws are the camera's). A compact mesh draws
    only as the GPU culling's indirect runs, which hold the camera's
    sections: the shadow pass needs runs of its own;
  - block entities the camera culled (their merged mesh is the camera's);
    entities it culled are drawn (`ShadowDraw::entities`);
  - the own body in first person (Iris draws it with `shadowPlayer`);
  - `shadowcomp` (compute in the test packs) and shadowcolor flips.
  Its sections and entities are culled on the frame's thread and its
  terrain drawn one draw per run (CPU time to measure); a GPU test of a
  known quad's map is still to write.
- **Draws a pack doesn't see yet**: lines, the glint, crumbling, the water
  mask and the outline aren't drawn while a pack draws the world.
- **Ids and light**:
  - block ids past 239 distinct ones are left out (Complementary has
    about 400): the meshes carry a byte;
  - the sentinel-lit draws other than entities and the hand (heads,
    leads, text displays, the fishing line, crystal beams) push the
    lightmap's colour, which the prelude reads as levels;
  - block models drawn as entities (falling blocks, an enderman's block)
    keep their cardinal shade: their vertices' `face` is a direction,
    which a model draw can't tell from no shade.
- **Pack features not read yet**: `flip.*`, `size.buffer.*`, raw custom
  textures (`.dat` with a format) and resource-location ones, `.mcmeta`
  filtering (the pack's textures read linear and repeating),
  `sampler3D`/cube samplers, image load/store, compute and geometry
  shaders.
- **Fallbacks**: packs without gbuffers programs (composite only) draw as
  vanilla; built-in programs for the missing ones.
- **The 1.17+ matrices** (`modelViewMatrix`, ...) in a fragment stage are
  the prelude's identity: the fragment prelude sets no matrices.
- **Aperture packs** (experimental): their loader and backend.
- **The matrices per frame** (`pack/standard.rs`, `pack/shadow.rs`): the
  uniforms' matrices and inverses (`gbufferModelView*`,
  `gbufferProjection*`, `shadowModelView*`, `shadowProjection*`, the
  prelude's frame block) are built with glam on the CPU each frame and
  written by name. Check whether numerobis' math calls (SIMD, as
  `math/simd`) or a helper in the majestix-vk layer (a typed std140 matrix
  write into the mapped ring) make it cheaper, measured against today's in
  the bench CSV.

### Post effects

Resource packs' chains run as vanilla runs them; left:

- **The hand's own depth** when chains follow (`integrate3DHudDepth`):
  chains after the hand see only its depth today.
- **The spectated entity's chain** (creeper, spider, enderman): needs
  `ClientboundSetCameraPacket`, which Melon doesn't handle yet.
- **`blur.json`** for the menu blur instead of `blur.rs`.
- **`gl_VertexIndex` in the pack outline pass** counts from the entity's
  place in the mesh arena; vanilla batches the frame's outlined vertices.
  Lumiere's markers read it.
- **A live check** of the chains on a server with Lumiere.

### Light and sky

The lightmap follows `LightmapRenderStateExtractor` (night vision, conduit
power, darkness, the boss bar's darkening, end flashes, the torch
flicker); left:

- **The End flash's sky quad and its sound** (`SkyRenderer`'s
  `endFlashBuffer`, the delayed `weather.end_flash` from the flash's
  angles): only its light is in.
- **Portal cooldown**: the overlay rises in any portal block; vanilla's
  `Entity.setAsInsidePortal` skips it while the portal cools down.
- **Corner precision** (deliberate): weighted smooth light (partial
  blocks) is kept in quarter levels (vanilla: 1/16), AO in sixtieths
  (vanilla: `floor(ao * 255)`), up to 1/8 level and 4/255 off; whole
  blocks are exact. More bits would grow `TerrainQuad`, whose spare byte
  is the shader packs' block id.

### Frame hitches

Measured per frame in the bench CSV (`melon --bench`). Left on the main
thread:

- **A mob texture's first load** (~0.2-0.7 ms each, mostly the pack
  lookup in `texture_with_meta`); a crowd spawning loads dozens.
- **The cloud mesh** (~3.4 ms per cell crossed at cloud range 128): built
  on a worker, it would swap in a frame later.
- **Leaving a singleplayer world** waits for the server's save
  (`IntegratedServer::drop` joins its shutdown): the window freezes.

### Frame time

The cutout terrain is the largest GPU pass (0.55-0.6 ms in `rise` and
`turn`), and its time follows its primitives, not its shading.

- **Back faces per face, not per section** (a compute pass before the
  draw), if it costs less than the primitives it saves.
- **~0.8 ms GPU time outside the passes**: PresentMon, copy or flip?
- **Parity**: atlas sampling as vanilla (`sampleNearest` on a LINEAR
  sampler, RGSS or anisotropic by the filtering option; Melon samples
  NEAREST), chunk fade-in (`ChunkVisibility`).

### SoC and integrated GPUs

- **Turnip renders untiled** (`gfx::loader::driver_defaults`,
  `TU_DEBUG=sysmem`): tiled, it replayed every terrain draw per tile, 70
  against 195 fps at render distance 12. The second run of the script
  checks it beside occlusion and plain draws (`MELON_NO_MULTIDRAW` was
  1.7 times faster tiled), and whether Mesa's `TU_AUTOTUNE_ALGO=prefer_sysmem`
  does the same without the debug switch.
- **Defaults for an SoC** (render distance, render scale) from that run.
- **Qualcomm's Windows driver**: the same bench there; it has no switch
  for its tiling, nor `VK_EXT_memory_budget`.
- **LRZ** goes off in the scene pass at the hand's depth clear
  (`clear_depth`) and at a pipeline that writes depth and blends
  (`TU_DEBUG=perf`); without LRZ it was only ~2 % slower.

### Memory

RSS is the whole process; the segment heap gives freed memory back.

- **Mesh arena blocks** hold their peak (VRAM through resizable BAR, or
  system RAM on an integrated GPU) until a whole 64 MiB block empties. Smaller blocks, or moving
  meshes out of sparse blocks: a section remembers which block its quads
  are in, so its draw records would move with them (majestix's
  "Defragmentation").
- **The integrated server** (~450-520 MiB of heap) grows while terrain
  generates; Pumpkin's side, not Melon's.

### The crate split

What the cut into `crates/` left behind:

- **`game` (22k lines) and `app`** stay one crate. `game`'s meshing and
  scene code (`level_meshes`, `block_meshes`, `entities`, `scene`) against
  its loop and input would be the next cut.

### Vulkan

Everything after `Device::adopt` goes through majestix-vk. Outside the
bring-up (loader, instance, device, probe, debug callback) `unsafe` is
left where SPIR-V is vouched for (`built_shader!` for the build script's,
`post::shader::compile_spirv` for shaderc's) and in `Renderer::drop`'s
`ManuallyDrop`.

- **The GPU tests** read textures back with a raw copy: textures lack
  `TRANSFER_SRC`, which majestix checks, and only the test would need it.
- **Paths not taken yet.** `features::GAME` asks for six capabilities;
  each of these would add a path beside the 1.0 one:
  - dynamic rendering (majestix-vk's passes take it when the plan has it;
    `GAME` doesn't ask for it);
  - host image copy (`VK_EXT_host_image_copy`): texture uploads without
    the staging buffer and its copy;
  - push descriptors, descriptor indexing, buffer device addresses: the
    per-draw sets and bindless (see majestix-vk's "Later").

### Code audit leftovers

From `notes/code-audit.md` (2026-11-24), not rechecked since:

- **macOS**: Cmd instead of Ctrl, Ctrl+click as right-click, layout key
  names; RSS, memory, CPU name, thread times and QoS classes; libstdc++
  paths x86_64 only.
- **Ship**: icon only for MSVC, static runtimes only for GNU; shaderc
  linking on Linux; `-fuse-ld=lld`; no line tables in release.
- **SIMD**: AVX-512F floats on Skylake-SP (clock drop); AVX-512 and VBMI
  untested here (Intel SDE). Neon ran on a Snapdragon X (melon-core's
  tests pass); melon-world's and the later crates' tests there are still
  to run.
- **Mesher**: decode 16 neighbours at a time, skip shell slabs nothing
  reaches, fluids through `LightCache`, one `MeshFlags` table, cull against
  `getFaceOcclusionShape`.
- **Per frame**: light BFS lookups and allocations, post chain names as
  `Vec<String>`, `is_fishing` O(players x entities), `nearest_player`
  string compares, texture paths behind a mutex, nametags rebuilt, the
  recipe book's `ItemKey`s, glyph lookups and `format!` per character, two
  `drain`s and a `Vec` per packet, a copy per encrypted packet.
- **Layout**: `Particle` ~230 B, `ClientEntity`'s inline `Appearance`,
  `Option<Mat4>` padding, `Glyph` behind a hash map.
- **Refactors**: swapchain and frame code shared by both renderers,
  `Pipelines::passes()`, an `EntityDraw` constructor and a model macro.
- **Reload** runs serially; the Unifont zip loads on the first CJK glyph.
- **TLS** behind inspecting proxies (`rustls-platform-verifier`).

### Features

- **Opus proximity voice chat** (`audio`): each speaker a `Binaural` /
  `Placed` source at their position.

### Lints, tests, CI

- **`clippy::pedantic`**, crate by crate, fixed in code, not allowed; a
  clean crate takes its own `[lints]` (the workspace's plus pedantic).
  Clean: melon-settings, melon-audio, melon-protocol, melon-assets,
  melon-base, melon-shaderpack, melon-net, melon-render, melon-gui, the bin
  (examples and tests too). Left: melon-world. Casts go through
  `miraculix::cast` (`nearest_as`, `saturating_as`, `wrapping_as`: the value
  `as` gives); in `const` code a counter of a narrower type widens without a
  cast, constant colours take `melon_core::math::argb`. Bool-heavy structs
  became bit sets (`melon_core::bits`: `bits!` enum + `Bits<T>`; options
  keep `melon_settings::flags`, text `Formats`). tests/integrated.rs was
  split up but its tests are all `#[ignore]` (integrated server): run them
  with `--ignored` to check.
  melon-core stays without pedantic: its lane and byte ops need
  `#[inline(always)]` (`inline_always`), `#[inline]` made the AVX sine 15
  times slower, posing 2-3 times, meshing 7 %; the fdlibm kernel keeps its
  one-letter names.
- **CI.** There is none. The GPU checks (melon-render's `vk_check.rs`) are unit
  tests that need a device and the Khronos validation layer; with lavapipe
  or SwiftShader they could run on a runner, as majestix-vk's could.

## melon-base

- **OpenGL and DirectX backends** beside Vulkan, for systems without a
  usable Vulkan driver, behind majestix-vk.

## majestix-vk

What Melon's renderer needs from it, most important first.

- **Queries**: `copy_query_pool_results`, for results read on the GPU.
- **Descriptor sets**:
  - sets naming the host's images: `Descriptor` takes majestix-vk's own
    `ImageView` and `Sampler`; a raw view can't be adopted;
  - texel buffers and immutable samplers: `create_descriptor_set` panics
    on `*_TEXEL_BUFFER` (no buffer views yet), and `Binding` has no
    immutable samplers;
  - more than four dynamic buffers in a set panic; the limits are kept
    inline in the `Copy` handle.
- **Pipelines**: tessellation and geometry stages, multisampled pipelines
  with sample shading (a pack's geometry shaders need the stage).
- **Swapchain**: `VK_EXT_swapchain_maintenance1` present fences, so a
  recreate no longer waits for the device to go idle.
- **Memory**: defragmentation (blocks are freed when empty, never
  compacted); priorities changed later (`VK_EXT_pageable_device_local_memory`'s
  `vkSetDeviceMemoryPriorityEXT`): a far mesh block lowered.

### Later

Melon calls none of these today.

- **Queue family transfers.** Barriers always pass `QUEUE_FAMILY_IGNORED`:
  no async compute or dedicated transfer queue without release and acquire
  pairs.
- **Recording on several threads**: secondary command buffers, or several
  primaries per frame from per-thread pools.
- **Bindless**: descriptor indexing (update-after-bind, partially bound)
  needs sets whose slots change one at a time, freed per epoch; or buffer
  device addresses.
- **Mesh shader draws** (`vkCmdDrawMeshTasksEXT`), routed by the plan.
- **Queue labels** (`vkQueueBeginDebugUtilsLabelEXT`) beside the command
  buffer ones.
- **CI** with lavapipe or SwiftShader for the GPU tests, and a benchmark of
  the liveness check's cost per command.

## numerobis

- **Timeline semaphores**, routed by the plan like the barriers: majestix's
  `Frames` waits on fences, submits signal binary semaphores only.
- **Generated wrappers for the remaining calls**: `scripts/gen-vulkan.py`
  writes them into majestix's `src/generated.rs` from the same `vk.xml` pass
  (each command's parent handle and its `externsync` parameters).
- **The copy bounds** (`format::copy_end`) are data plus logic too and could
  move beside `format::block` once a second host needs them.
- **Image layouts between passes** stay the host's job (correctness, not
  memory safety); a declarative pass list (which pass reads and writes
  what) could derive them later.

## Pumpkin (the integrated server)

Where the fork differs from a vanilla server. Melon follows vanilla, so
these are fixed in Pumpkin (the `mod-zip` checkout), not worked around in
Melon, and carried upstream from there.

### Fixed in `mod-zip`, to carry upstream

- **A loaded burning entity shows no fire** (`Entity::read_nbt`): it stored
  `HasVisualFire` without setting the shared on-fire flag, and
  `set_on_fire` only sends a change, so clients never saw the fire of an
  entity that burned when its chunk was saved.

### Open

- **Button clicks reach the presser.** `ButtonBlock::press` plays its
  click with `play_block_sound` for everyone; vanilla's `ButtonBlock.playSound`
  skips the pressing player (`level.playSound(player, …)`), whose client
  plays it itself. Melon's echo check hides the copy only when the names
  match, so cherry, bamboo and nether wood buttons click twice.
- **Sounds by block set and wood type.** Doors, trapdoors and buttons pick
  their sounds by `minecraft:wooden_*` tags (`doors.rs`, `trapdoor.rs`,
  `redstone/buttons.rs`, "Todo: The sounds should be from BlockSetType"):
  others hear plain wood for cherry, bamboo, crimson and warped where
  vanilla's `BlockSetType` has their own sounds.
- **World files survive a system crash.** After a bluescreen (2026-11-29)
  a world's `level.dat` and `level.dat_old`, `data/minecraft/*.dat`
  (`world_gen_settings.dat` with the only copy of a random seed), the
  player's `.dat` and advancements, and two `poi` regions were all
  zeroes: NTFS had kept their names and sizes, not their bytes. The world
  no longer opens ("NBT reading was cut short: invalid gzip header").
  - `AnvilLevelInfo::write_world_info` (`world_info/anvil.rs`) writes
    `level.dat_new` and renames it over `level.dat` without syncing it
    first, and its `fs::copy` to `level.dat_old` isn't synced either, so
    both go at once; `write_level_dat` and the `data/` and player files
    are overwritten in place (`File::create`), unsynced.
  - Fix: every such file through `chunk::io::write_file_atomically`
    with `sync` (a temporary file, `sync_data`, rename), the folder
    synced after the rename (the helper doesn't yet); `level.dat_old`
    from the last good `level.dat` by rename, not a copy written
    alongside.
  - Two region files written in the last second (`r.2.4`, `r.2.5`) are
    mostly zeroes too: check which chunk saves pass `sync: false`.
  - Vanilla: `NbtIo.writeCompressed` to a temporary file, then
    `Util.safeReplaceFile`, which keeps the old file as `_old`.
