# TODO

What is open, per crate. Smaller spots stay in the code as
`// TODO(<area>): …` (`perf`, `parity`, `mods`, `macos`, …), next to what
they are about; this file holds the plans that span modules or crates.

Melon is on majestix-vk 0.4.0 (patched in by path until it is published) and
numerobis 0.7.0.

**Next:** a live check of the post chains on a server with Lumiere, then
the post work in "Post effects and shader packs".

## melon (the client)

### The crate split

The client is ten crates in `crates/` (the layering is in `src/lib.rs`);
the bin keeps `game` and `app`. Code names other crates by their own names
(`melon_world::chunk::Chunk`); no crate re-exports another's items, but
melon-net's `Stream`, which `join_stream` takes. What the cut left behind:

- **Widened visibility.** What was `pub(crate)` in a moved module is `pub`
  now, so the crates above still reach it. `unreachable_pub` catches only
  `pub` in private modules (395: 124 in the bin, 108 in melon-render, 76 in
  melon-world); what a public module exports but no other crate uses needs
  a search across the crates.
- **Test helpers outside tests.** Other crates' tests use
  `util::xorshift`, `Lang::empty`/`from_pairs`, `assets::test_root` and
  `test_post_chains`, `Chunk::new`, `TranslucentMesh::sorted_quads` and
  `mesh::quads_of_index_list`, so they are compiled always; a
  `test-support` feature in dev-dependencies would hide them again.
- **`game` (22k lines) and `app`** stay one crate. `game`'s meshing and
  scene code (`level_meshes`, `block_meshes`, `entities`, `scene`) against
  its loop and input would be the next cut.

### The renderer onto majestix-vk

Memory, textures, meshes, per-frame buffers, passes and pipelines are on
it (see `notes/majestix.md`); 426 `unsafe` blocks are left, ~322 in
melon-render, ~104 in melon-base's `gfx`. In this order:

1. **The draws** (`record/*`, `post/record.rs`, `pipeline/ui.rs`) on
   `InPass` instead of `rec.raw()`: the bind cache wraps an `InPass`,
   the arenas hand out their majestix buffers.
2. **Occlusion culling** (`occlusion.rs`): pipelines, sets and the pyramid
   on majestix, recording with step 1; then the swapchain rebuild needs no
   device wait.
3. **The GPU timer's commands** once the recording hands out `Commands`.
4. **What is left of `vk_util`** (raw buffers and render passes, for the
   tests and the culling), then the crate split into blocks
   (setup, memory, cull, pass, record, post, hdr, query, frame).

### Post effects and shader packs

Resource packs' chains run as vanilla runs them; shader packs come in the
OptiFine/Iris format, a Melon shader type (with hardware ray tracing) after
that.

- **The rest of post on majestix-vk.** The chains are on it (images, effect
  textures, one loaded `Pass`, pipelines, sets, barriers; the main depth
  and the swapchain views too). Raw still: the glowing-entity draw and the
  pack outline pipeline (built against the raw `color_pass`) and the
  outline blit (inside the scene's raw `resume` pass); they move with the
  scene passes. A graph core for the shader packs' composite passes grows
  from `post/gpu.rs`.
- **The hand's own depth** when chains follow (`integrate3DHudDepth`):
  chains after the hand see only its depth today.
- **The spectated entity's chain** (creeper, spider, enderman): needs
  `ClientboundSetCameraPacket`, which Melon doesn't handle yet.
- **`blur.json`** for the menu blur instead of `blur.rs`.
- **`gl_VertexIndex` in the pack outline pass** counts from the entity's
  place in the mesh arena; vanilla batches the frame's outlined vertices.
  Lumiere's markers read it.
- **Shader packs**: loading and picking (M2), the GLSL translator (M3), the
  pipeline (M4), breadth (M5).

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

### Features

- **Opus proximity voice chat** (`audio`): each speaker a `Binaural` /
  `Placed` source at their position.

### Vulkan paths not taken yet

`features::GAME` asks for six capabilities; these others would each add a
path beside the 1.0 one:

- **Memory priorities.** `PageableDeviceLocalMemory` is on (with
  `VK_EXT_memory_priority` beneath it), but every allocation keeps the
  default priority. Render targets high, far mesh blocks low
  (`vkSetDeviceMemoryPriorityEXT`) would decide what pages out first.
- **Dynamic rendering.** majestix-vk's passes take it when the plan has it,
  but Melon's own render passes are raw and `GAME` doesn't ask for it.
- **Host image copy** (`VK_EXT_host_image_copy`): texture uploads without
  the staging buffer and its copy.
- **Push descriptors, descriptor indexing, buffer device addresses**: the
  per-draw sets and bindless (see majestix-vk's "Later").

### Lints, tests, CI

- **`clippy::pedantic`**, as majestix-vk and keinbonus have it. Shared lints
  live in `[workspace.lints]`; pedantic gives 5777 warnings: melon-world
  2856, melon-gui 973, the bin 445, melon-base and melon-render 302 each,
  melon-net 264, melon-core 247, melon-protocol 125, melon-assets 107,
  melon-audio 95, melon-settings 61. ~2000 `must_use_candidate`, ~2200
  casts (mostly game math), the rest docs and style. Fixed in code, not
  allowed, crate by crate from the small ones up; a crate that is clean
  takes its own `[lints]` (the workspace's plus pedantic) until all are.
- **CI.** There is none. The GPU checks (melon-render's `vk_check.rs`) are unit
  tests that need a device; with lavapipe or SwiftShader they could run on
  a runner, as majestix-vk's could.

## melon-base

- **OpenGL and DirectX backends** beside Vulkan, for systems without a
  usable Vulkan driver, behind majestix-vk; they need `gfx` and the
  renderer fully on it first.

## majestix-vk

What Melon's renderer needs from it, most important first. Done in 0.4.0:
arenas and growing staging, priorities, dedicated allocations, budgets per
heap, pool reuse, statistics and occlusion queries, `upload_images`,
`InPass::end`, HDR metadata.

### Queries

- **`copy_query_pool_results`**, for results read on the GPU.

### Descriptor sets

- **Sets naming the host's images.** `Descriptor` takes majestix-vk's own
  `ImageView` and `Sampler`; a raw view can't be adopted.
- **Texel buffers and immutable samplers.** `create_descriptor_set` panics
  on `*_TEXEL_BUFFER` (no buffer views yet), and `Binding` has no immutable
  samplers.
- **More than four dynamic buffers in a set** panic; the limits are kept
  inline in the `Copy` handle.

### Pipelines

- **Specialization constants, tessellation and geometry stages,
  multisampled pipelines with sample shading**: `Graphics` has none.

### Swapchain

- **`VK_EXT_swapchain_maintenance1`** present fences, so a recreate no
  longer waits for the device to go idle.

### Memory

- **Defragmentation.** Blocks are freed when empty, never compacted.
- **Priorities changed later** (`VK_EXT_pageable_device_local_memory`'s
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
