# TODO

What is open, per crate. Smaller spots stay in the code as
`// TODO(<area>): …` (`perf`, `parity`, `mods`, `macos`, …), next to what
they are about; this file holds the plans that span modules or crates.
How the shader packs work is in the module docs of `melon-shaderpack` and
`melon-render/src/pack`.

**Next:** the shader packs' shadow pass gaps (below), then the draws a
pack doesn't see yet.

## melon (the client)

### Shader packs

- **Uniforms that read zero** (logged once per pack, "uniforms read
  zero"): the `dh*` ones, Iris's `currentRenderedItemId` (items, armour
  and block items as they draw), `biome_category` with `CAT_*` (vanilla
  has no categories since 1.19: a table from the biome tags).
  `atlasSize` reads 0 on an entity or the hand drawing from the block
  atlas (item entities, held blocks), where Iris gives the atlas.
- **shaders.properties switches** not read: `beacon.beam.depth`,
  `separateEntityDraws` (Bliss), `frustum.culling` (BSL turns it off),
  `shadow.culling`, `particles.ordering`, `dynamicHandLight`. Taken in
  part:
  - `alphaTest.*` only as `GREATER`/`GEQUAL` or off (the pipelines' alpha
    test is a `>` against a specialization constant);
  - `shadowPlayer` keeps every player in the shadow pass, Iris only the
    local one.
- **The shadow pass** (`pack/shadow.rs`) leaves out:
  - the translucent terrain on the compact multi-draw path (water casts
    no shadow there). A compact mesh draws only as the GPU culling's
    indirect runs, which hold the camera's sections: the shadow pass needs
    runs of its own;
  - block entities the camera culled (their merged mesh is the camera's);
  - the own body in first person (Iris draws it with `shadowPlayer`);
  - `shadowcomp` (compute in the test packs) and shadowcolor flips.
  Also: measure the CPU time of its culling on the frame's thread and its
  one draw per run; write a GPU test of a known quad's map.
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
  uniforms' matrices and inverses are built with glam on the CPU each
  frame and written by name. Check whether numerobis' math calls (SIMD)
  or a typed std140 matrix write in majestix-vk make it cheaper, measured
  against today's in the bench CSV.
- **A Melon shader type** (with hardware ray tracing), after the
  OptiFine/Iris gaps.

### Mods

- **The WASM runtime once per game session, not per world.** Every join
  builds a new `ClientMods` (`src/game/mods.rs`): manifests read again,
  engine and linker, components loaded and instantiated, `init` run (up to
  10 s) and a new epoch thread. Mods only change in `prepare_mods` at start
  or a reload. Keep engine, worker and modules for the session and send
  `world-joined` / `world-left` events (new in the WIT); modules keep their
  state (a search index) and joining gets faster. The `server.remote`
  filter then picks which modules hear a world's events instead of which
  start.
- **One `ModSet` for every reader.** `apply_from_game_dir`
  (`melon-world/src/creative_tabs.rs`) runs `live::load_all`,
  `register_data`, `recipes::layers::load_extracted`, `look::install` and
  `apply_extracted_mods`, each walking the extracted folders again;
  `look::mod_name` and `find_modules` parse `melon-mod.toml` once more.
  Build the set (manifest, paths, namespaces, config) once after `prepare`
  and hand it to all of them: less I/O on a reload, one answer to which
  mods are on.
- **One panel drawer.** Look lines (`melon-world/src/look/element.rs`,
  drawn in `melon-gui/src/hud/look/`) and WASM panels
  (`wit/client/gui/panel.wit`, drawn in `melon-mods/src/panel/draw.rs`)
  share `item_slot` and `text`, but lay out and draw text, items and bars
  twice. Translate look lines into `panel::Op` on load and draw both
  with one drawer; each then gets the other's new elements.
- **Game data for mods from the server.** `melon-world/src/data_api`
  computes loot, ores, trades and anvil/grindstone uses from
  `pumpkin_data`: right in singleplayer, vanilla values on a server with
  datapacks (the WIT docs say so). A `melon:data` channel like
  `melon:look`, through which Pumpkin sends its real tables; the local
  tables stay the fallback for vanilla servers.

### Post effects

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

- **The End flash's sky quad and its sound** (`SkyRenderer`'s
  `endFlashBuffer`, the delayed `weather.end_flash` from the flash's
  angles): only its light is in.
- **Portal cooldown**: the overlay rises in any portal block; vanilla's
  `Entity.setAsInsidePortal` skips it while the portal cools down.

### Frame hitches

Left on the main thread (bench CSV, `melon --bench`):

- **A mob texture's first load** (~0.2-0.7 ms each, mostly the pack
  lookup in `texture_with_meta`); a crowd spawning loads dozens.
- **The cloud mesh** (~3.4 ms per cell crossed at cloud range 128): built
  on a worker, it would swap in a frame later.
- **Leaving a singleplayer world** waits for the server's save
  (`IntegratedServer::drop` joins its shutdown): the window freezes.

### Frame time

- **Back faces per face, not per section** (a compute pass before the
  draw), if it costs less than the primitives it saves: the cutout
  terrain is the largest GPU pass (0.55-0.6 ms in `rise` and `turn`) and
  follows its primitives, not its shading.
- **~0.8 ms GPU time outside the passes**: PresentMon, copy or flip?
- **Parity**: atlas sampling as vanilla (`sampleNearest` on a LINEAR
  sampler, RGSS or anisotropic by the filtering option; Melon samples
  NEAREST), chunk fade-in (`ChunkVisibility`).

### SoC and integrated GPUs

- **Turnip tiled vs. untiled, second run**: the script checks untiled
  beside occlusion and plain draws (`MELON_NO_MULTIDRAW` was 1.7 times
  faster tiled), and whether Mesa's `TU_AUTOTUNE_ALGO=prefer_sysmem` does
  the same without the debug switch.
- **Defaults for an SoC** (render distance, render scale) from that run.
- **Qualcomm's Windows driver**: the same bench there; it has no switch
  for its tiling, nor `VK_EXT_memory_budget`.
- **The 16-byte quad corner** (commented out beside
  `melon-render/src/frame/mod.rs:774`): measured within noise on an
  RTX 3080 in 4K and left out, but on Adreno/Turnip with shared bandwidth
  the quad table would be a third smaller (24 to 16 bytes a corner).
  Measure it with `tools/soc-bench.sh`.
- **LRZ** goes off in the scene pass at the hand's depth clear
  (`clear_depth`) and at a pipeline that writes depth and blends
  (`TU_DEBUG=perf`); worth ~2 %.

### Memory

- **Mesh arena blocks** hold their peak (VRAM through resizable BAR, or
  system RAM on an integrated GPU) until a whole 64 MiB block empties.
  Smaller blocks, or moving meshes out of sparse blocks: a section
  remembers which block its quads are in, so its draw records would move
  with them (majestix's "Defragmentation").

### The crate split

- **`game` (22k lines) and `app`** stay one crate. `game`'s meshing and
  scene code (`level_meshes`, `block_meshes`, `entities`, `scene`) against
  its loop and input would be the next cut.
- **`melon-world`** holds about a third of the workspace's lines:
  `melon-world/src/entity` (models and animations) as a crate of its own
  would shorten its incremental builds.

### Vulkan

- **Paths not taken yet.** Each of these would add a path beside the 1.0
  one; `features::GAME` asks for none of them:
  - dynamic rendering (majestix-vk's passes take it when the plan has it;
    `GAME` doesn't ask for it);
  - host image copy (`VK_EXT_host_image_copy`): texture uploads without
    the staging buffer and its copy;
  - push descriptors, descriptor indexing, buffer device addresses: the
    per-draw sets and bindless (see majestix-vk's "Later").

### Code audit leftovers

From the code audit of 2026-11-24, not rechecked since:

- **macOS**: Cmd instead of Ctrl, Ctrl+click as right-click, layout key
  names; RSS, memory, CPU name, thread times and QoS classes; libstdc++
  paths x86_64 only.
- **Ship**: icon only for MSVC, static runtimes only for GNU; shaderc
  linking on Linux; `-fuse-ld=lld`; no line tables in release.
- **SIMD**: AVX-512F floats on Skylake-SP (clock drop); AVX-512 and VBMI
  untested here (Intel SDE). melon-world's and the later crates' tests
  on a Snapdragon X are still to run (melon-core's pass there).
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

### Controllers & split screen

Devices come from `automatix` (sibling repo, SDL3 built in). The client
starts it once (`src/app/pads.rs`, Single mode, own thread, drained each
frame). Done: pads are found and logged; a new pad's first press asks whose
it is (`DeviceJoinScreen`, remembered in `melon-controllers.txt`); the
player's pads steer the menus (d-pad = Tab, confirm = Enter, back = Escape).
The launcher's Settings → Controllers shows every pad, its input live, and
rumble/LED tests.

- **Playing with a pad:** `key.gamepad.*` binds in `melon-input`, analogue
  movement in `MoveInput`, stick look with curve and dead zone (read from
  `snapshot()` where `MouseMotion` is handled now), hotbar on the bumpers,
  a virtual cursor in GUIs (stick or touchpad), glyphs in the HUD and
  tooltips from the user's assets
  (`<assets>/melon/gui/controller/<glyph_set>/<button>.png`, the family's
  `fallback` until a set is there).
- **Extras:** paddles and extra buttons, gyro aim with a bow, touchpad
  look, trigger rumble; the DualSense speaker over USB only (a 4-channel
  USB audio device: a second output in `melon-audio`).
- **Split screen** (the big one, its own phase): several sessions in
  `RunningState`, reusing what can be shared (level meshes and chunk data
  of players in one dimension, assets, pipelines). Each player joins
  directly with a registered account or offline; the join screen's "Add
  Another Player" is greyed until then. Several viewports per frame,
  several windows/presenters for several screens, GUI scale per viewport.
  Dual GPU later. A split-screen profile per user (binds, sensitivity,
  device, position), tied to an instance or global, used only in split
  screen. Shared mode needs `DeviceEvents::Always` for raw input without
  focus, and a cursor per player.
- **Screen off while playing with a pad, Linux and macOS:** pad input
  counts as the user's only on Windows so far (`platform::user_active`,
  `SetThreadExecutionState`). Linux needs D-Bus
  `org.freedesktop.ScreenSaver.SimulateUserActivity` (or the idle-inhibit
  portal), macOS `IOPMAssertionDeclareUserActivity`.
- **More pads by name:** families beyond SDL's own drivers go by protocol
  (`Generic`) until they get a table entry.
- **Wayland:** no device ids, so all keyboards are one and all mice are
  one; an evdev backend would tell them apart. Precision-touchpad raw data
  on Windows. Maybe a Melon phone app (phone pads work now as virtual
  Xbox/DS4 pads).

### Features

- **Opus proximity voice chat** (`audio`): each speaker a `Binaural` /
  `Placed` source at their position.
- **Chat gaps against vanilla** (found 2026-12-05):
  - `ChatAbilities` restrictions (`overlay/chat/abilities.rs`): the red
    `chat_screen.commands_not_allowed` / `messages_not_allowed` lines and
    `hasAllowedInput` (messages through `/say`, `/msg`).
  - Arguments vanilla completes on the client but Melon asks the server for:
    `block_state`, `block_predicate`, `item_stack`, `item_predicate`,
    `particle`, `objective_criteria`, selector options after `@e[`, and
    `slot_source`. Same list, one round trip later.
  - Values never checked on the client (never red, no error line): entity
    selectors and names, block/item states and predicates, NBT, components,
    resource ids, `dimension`, `uuid`, `angle`, `rotation`, `swizzle`, the
    ranges.
  - On macOS vanilla uses Cmd for the edit shortcuts and word jumps; Melon
    uses Ctrl everywhere.
- **Social, reporting and friends screens** (built 2026-12-05, never seen on
  screen):
  - Check layout and pixel positions in game against vanilla.
  - The skin report shows the skin flat; vanilla's is the rotating 3D model.
  - Players known only from chat get their UUID's default skin; fetch theirs.
  - Keyboard focus: the row buttons, the attestation checkbox, the chat
    selection list and the friends overlay's rows can't be reached.
  - The friends overlay clips long status text where vanilla scrolls it.
  - The account's user properties are fetched (`friends::user_properties`),
    but the chat lines (`overlay/chat/lines.rs`) still filter player messages
    by the chat visibility setting alone, not by `ChatAbilities`.
- **Mod recipe books** can only open beside a vanilla menu: `ContainerKind` is
  a closed enum.
- **High Contrast option:** the pack is on the pack screen, but vanilla's
  `Options.highContrast` (Accessibility toggle that adds/removes the pack, and
  is flipped when the pack is picked) doesn't exist yet. Also missing there:
  Shift+Up/Down to move packs.
- **World icon while paused:** vanilla copies the level before the GUI and
  blur, so it takes `icon.png` under any screen; Melon can only copy the
  finished frame and waits until no screen covers the world. Needs a
  pre-UI capture in melon-render (Vulkan and GL).
- **Server skins** (`skin_from_textures`) still download without the disk
  skin cache; `Store::texture` could serve them.
- `skin_cache::reupload` is unused until the client recovers from a device
  loss instead of exiting.

### Lints, tests, CI

- **Two integrated tests fail** (`--ignored`), at HEAD too (2026-12-02):
  `a_click_boards_a_boat_and_sneaking_gets_off` ("the minecart boarded
  didn't happen") and `a_steered_boat_follows_its_client_until_it_jumps`
  ("the boat followed didn't happen"). Client or Pumpkin, not found yet.
- **melon-world's aarch64 sort kernel** under `#[inline]` instead of
  `inline(always)`: unmeasured (the x86 kernels measured the same).
- **CI.** There is none, nor in the launcher or pumpkin-mod. The GPU checks
  (melon-render's `vk_check.rs`) are unit tests that need a device and the
  Khronos validation layer; with lavapipe or SwiftShader they could run on
  a runner, as majestix-vk's could. One workflow: `cargo test --profile
  fast`, clippy with the workspace lints, lavapipe for `vk_check.rs`
  (`MELON_VULKAN=1.0` and `1.3`), Mesa llvmpipe for `--features opengl`,
  a job without default features (`mods`, `hdr` off), and for pumpkin-mod
  one that packs and loads the example mod.
- **Git dependencies on branches.** Pumpkin on `mod-zip`, pumpkin-mod on
  `main` (here and in the launcher, which also takes melon-base from
  `main`). The lockfiles pin them, but any `cargo update` pulls the branch
  head unnoticed: tags or `rev`s, at least for melon-base and pumpkin-mod.

## The launcher (Melon-Launcher)

### Content menu (mods, plugins, shader packs)

- **Mod configs.** The settings button opens `config/<mod id>/`, a
  convention the game doesn't use yet: mods have no config of their own.
- **Plugin data lands outside the instance.** Pumpkin puts it in
  `plugins/data/<name>` relative to the working directory, and the launcher
  starts Melon in its own. Setting the game's working directory to the
  instance would fix it, but `melon_base::home::dir()` finds a source
  checkout's home through the working directory (and `lang/`, `assets/`
  are looked for there too): pass `MELON_HOME` along first.
- **Market downloads are not verified.** Each download is signed anew
  (Ed25519, `/api/v1/rest/public-key`), so its hash differs every time;
  check the signature instead.
- **Updates.** Neither the market's `check-update` nor newer Modrinth
  versions are looked at.
- **Modpack import** as a new instance, reading `melon-pack.json`.
- **Mod portal follow-ups.** Browse lists the MelonMC portal and installs only zips its
  minisign key signed for that mod, version and SHA-256. Missing: a startup check for newer
  portal versions, the website's "Install in launcher" button (a link the launcher takes),
  and a first real download tried in the window.
- **pumpkin-mod leaves a disabled mod's plugin copy** (`plugins/<id>.wasm`)
  loading; the launcher renames it to `.deactivated` along with the mod.
  The fix belongs in pumpkin-mod's `prepare` (Pumpkin-mod-zip hotfix).
- Not tried in the window yet: the layout at the smallest window size, the
  tabs, the browse lists and an export.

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
- **The copy bounds** (`format::copy_end`) could move beside
  `format::block` once a second host needs them.
- **Image layouts between passes**: a declarative pass list (which pass
  reads and writes what) could derive them; the host sets them today.

## Pumpkin (the integrated server)

Fixed in the `mod-zip` checkout, not worked around in Melon.

### To carry upstream

- **A loaded burning entity shows no fire** (`Entity::read_nbt`, fixed in
  `mod-zip`): it stored `HasVisualFire` without setting the shared on-fire
  flag, and `set_on_fire` only sends a change, so clients never saw the
  fire of an entity that burned when its chunk was saved.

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
  zeroes: NTFS had kept their names and sizes, not their bytes.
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
