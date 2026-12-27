//! The terrain's draws, on the fastest of four paths the device allows.
//! Each draws the same picture; a faster one only saves CPU work, and the
//! counted one also skips sections the depth hides.
//!
//! | Path | Needs | How |
//! |---|---|---|
//! | [`TerrainPath::PerDraw`] | Vulkan 1.0 | one `vkCmdDrawIndexed` per run of a chunk's quads, its offset pushed |
//! | [`TerrainPath::Gathered`] | `first_instance` (OpenGL 4.2 base instance; emulated by a uniform below) | the quad meshes' commands gathered before the frame (`indirect.rs`), one draw each, its offset read by the instance index instead of pushed |
//! | [`TerrainPath::MultiDraw`] | `multiDrawIndirect`, `drawIndirectFirstInstance` (1.0 features); OpenGL 4.3 with `gl_BaseInstance` | the quad meshes' commands gathered before the frame (`indirect.rs`), one `vkCmdDrawIndexedIndirect` per buffer run |
//! | [`TerrainPath::Counted`] | multi-draw, `drawIndirectCount` (core 1.2 or `VK_KHR_draw_indirect_count`), `MELON_OCCLUSION=1` | two-phase GPU occlusion culling (`occlusion.rs`) packs the commands, `vkCmdDrawIndexedIndirectCount` draws what it kept |
//!
//! The translucent sections are gathered too, one multi-draw (or run of
//! draws) per stretch that shares its vertex and index buffers. With
//! multi-draws and compute, the solid and cutout quads are expanded per
//! section on the GPU (`expand.rs`) unless `MELON_NO_EXPAND=1`. Each translucent section draws through its own index
//! list, sorted far to near (vanilla's sorted index buffers), so a sort
//! uploads only that. Vertex meshes (lava) always take the per-draw path.

use crate::pass::scene::{Into, ScenePass};
use crate::pipeline::world::{DrawLight, FogInput, Mode};
use crate::{
    ChunkDraw, IndexMeshId, MeshId, QuadMeshId, RenderLayer, Renderer, TerrainMesh, WorldDraw,
};
use glam::{Mat4, Vec3};
use majestix_core::backend::{Commands, InPass as InPassOf};
use majestix_core::desc::IndexType;

use crate::cull::indirect::{Pass, Phase, Run, corner_offset, quad_draws};
use crate::pipeline;
use crate::query::Timer as _;
use melon_world::mesh::wide_indices;
use miraculix::cast::Cast;

/// How the terrain's quad meshes are drawn, fixed when the renderer is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerrainPath {
    PerDraw,
    Gathered,
    MultiDraw,
    Counted,
}

impl TerrainPath {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::PerDraw => "per draw",
            Self::Gathered => "gathered, one draw each",
            Self::MultiDraw => "multi-draw",
            Self::Counted => "multi-draw with GPU counts (occlusion culling)",
        }
    }
}

impl<P: crate::Platform> Renderer<P> {
    /// The path [`Self::record_terrain`] takes.
    pub(crate) fn terrain_path(&self) -> TerrainPath {
        match (&self.cull.indirect, &self.cull.occlusion) {
            (Some(_), Some(_)) => TerrainPath::Counted,
            (Some(indirect), None) if !indirect.multi() => TerrainPath::Gathered,
            (Some(_), None) => TerrainPath::MultiDraw,
            (None, _) => TerrainPath::PerDraw,
        }
    }

    /// The opaque terrain (`layer` [`RenderLayer::Terrain`]: solid, then
    /// cutout) or the translucent one, on the device's path.
    pub(super) fn record_terrain(
        &self,
        world: &WorldDraw,
        layer: RenderLayer,
        view_proj: Mat4,
        pass: &mut ScenePass<'_, '_, P::B>,
    ) {
        let passes: &[(Mode, &[ChunkDraw])] = if layer == RenderLayer::Translucent {
            &[(Mode::TranslucentTerrain, &world.translucent)]
        } else {
            &[(Mode::Solid, &world.chunks), (Mode::Opaque, &world.cutout)]
        };
        let light = world.light([1.0; 4]);
        let multi = self.cull.indirect.is_some().then_some(Phase::First);
        // Phase 2 draws the rest: what the culling let through and the
        // vertex meshes (lava), which it doesn't cull.
        let occluding = layer == RenderLayer::Terrain && self.recording.occluding.get();
        for &layer_draws in passes {
            let at = (view_proj, &light);
            self.draw_terrain_layer(pass.in_pass(), world, layer_draws, at, multi, !occluding);
        }
        if occluding {
            self.cull_terrain(view_proj, pass);
            for &layer_draws in passes {
                let at = (view_proj, &light);
                let phase = Some(Phase::Second);
                self.draw_terrain_layer(pass.in_pass(), world, layer_draws, at, phase, true);
            }
        }
    }

    /// The translucent terrain into `ip`, in one of Improved Transparency's
    /// stages (`pass::oit`).
    pub(crate) fn record_translucent_terrain(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        view_proj: Mat4,
    ) {
        let light = world.light([1.0; 4]);
        let multi = self.cull.indirect.is_some().then_some(Phase::First);
        let draws = (Mode::TranslucentTerrain, &world.translucent[..]);
        self.draw_terrain_layer(ip, world, draws, (view_proj, &light), multi, true);
    }

    /// One terrain layer's draws: `phase`'s multi-draws, when there are
    /// any, and with `rest` the draws they leave out. In a pack's shadow
    /// pass, its lists one draw per run, untimed (the pass is timed whole).
    pub(super) fn draw_terrain_layer(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        (mode, chunks): (Mode, &[ChunkDraw]),
        (view_proj, light): (Mat4, &DrawLight),
        phase: Option<Phase>,
        rest: bool,
    ) {
        let by_multi = phase.is_some() && matches!(mode, Mode::Solid | Mode::Opaque);
        let label = match mode {
            Mode::Solid => "solid",
            Mode::Opaque => "cutout",
            Mode::TranslucentTerrain => "translucent",
            _ => "terrain",
        };
        let shadow = self.pack_shadow();
        // Improved Transparency's stages are timed whole.
        let timed = !shadow && self.recording.oit.get() == crate::record::OitDraw::Off;
        if timed {
            self.gpu_timer.counted_pass(ip, label);
        }
        if let Some(phase) = phase
            && by_multi
        {
            self.draw_terrain_multi(ip, world, mode, view_proj, light, phase);
        }
        // The gathered translucent multi-draws are the camera's; the shadow
        // pass has compact runs of its own, and draws the rest one by one.
        let rest = rest
            && !(mode == Mode::TranslucentTerrain
                && !shadow
                && (self.draw_compact_multi(ip, world, view_proj, light)
                    || self.draw_sorted_multi(ip, world, view_proj, light)));
        if mode == Mode::TranslucentTerrain && shadow {
            self.draw_shadow_compact(ip, world, view_proj, light);
        }
        let mut bound: Option<bool> = None;
        let mut own_indices = false;
        // The sorted meshes' index buffer last bound: most share an arena block.
        let mut index = None;
        for chunk in chunks.iter().filter(|_| rest) {
            let quads = matches!(chunk.mesh, TerrainMesh::Quads(_));
            if quads && by_multi {
                continue;
            }
            if bound != Some(quads) {
                index = None;
                let ok = if quads {
                    self.bind_terrain_pass(ip, world.atlas, mode)
                } else {
                    self.bind_world_pass(ip, world.atlas, mode)
                };
                if !ok {
                    bound = None;
                    continue;
                }
                bound = Some(quads);
            }
            let at = (view_proj, world.offset(chunk.origin));
            match chunk.mesh {
                TerrainMesh::Quads(id) => {
                    self.draw_terrain_quads(ip, id, at, light, &chunk.range.into());
                }
                TerrainMesh::Vertices(id) => self.draw_world_mesh(
                    ip,
                    id,
                    at,
                    &light.fogged(FogInput::Chunk),
                    Some(&chunk.range.into()),
                ),
                TerrainMesh::Sorted { vertices, indices } => {
                    let light = light.fogged(FogInput::Chunk);
                    own_indices |=
                        self.draw_sorted_mesh(ip, (vertices, indices), at, &light, &mut index);
                }
                // Only as multi-draws: a frame whose list mixes them with
                // vertex meshes (while the meshes are made again) leaves them out.
                TerrainMesh::Compact { .. } => {}
            }
        }
        if own_indices {
            // What follows draws through the shared quad indices again.
            InPassOf::bind_index_buffer(ip, self.memory.meshes.index_buffer(), 0, IndexType::U16);
        }
        if timed {
            self.gpu_timer.mark_in(ip, label);
        }
    }

    /// The translucent sections as gathered multi-draws of compact quads
    /// (see [`crate::memory::compact`]), far to near; whether it drew them.
    fn draw_compact_multi(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        view_proj: Mat4,
        light: &DrawLight,
    ) -> bool {
        let Some(indirect) = &self.cull.indirect else {
            return false;
        };
        if !indirect.sorted_ready() || !indirect.sorted_compact() {
            return false;
        }
        self.draw_compact_runs(ip, world, (view_proj, light), indirect.sorted_runs())
    }

    /// A shader pack's shadow camera's compact translucent sections, as the
    /// multi-draws gathered for it (see [`crate::cull::indirect`]).
    fn draw_shadow_compact(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        view_proj: Mat4,
        light: &DrawLight,
    ) {
        if let Some(indirect) = &self.cull.indirect
            && !indirect.shadow_runs().is_empty()
        {
            self.draw_compact_runs(ip, world, (view_proj, light), indirect.shadow_runs());
        }
    }

    /// `runs` of the gathered compact translucent draws; whether it could.
    fn draw_compact_runs(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        (view_proj, light): (Mat4, &DrawLight),
        runs: &[crate::cull::indirect::SortedRun],
    ) -> bool {
        use crate::pack::prelude::DrawKind;
        let pass = self.pack_pipeline(
            Mode::TranslucentTerrain,
            DrawKind::Compact,
            self.pipes().translucent_compact,
        );
        let (Some(indirect), Some(pass), Some(compact)) =
            (&self.cull.indirect, pass, &self.memory.compact)
        else {
            return false;
        };
        let (Some((commands, draws)), Some(tables)) =
            (indirect.sorted(self.frames.current), compact.set.as_ref())
        else {
            return false;
        };
        if !self.bind_world_pipeline(ip, world.atlas, pass) {
            return false;
        }
        self.recording.stage.set(17);
        ip.bind_sets(1, &[tables, &draws]);
        self.push_world(ip, view_proj, Vec3::ZERO, &light.fogged(FogInput::Chunk));
        let stride = indirect.stride();
        for run in runs {
            let (Some(quads), Some(orders)) = (
                self.memory.translucent_quads.block_buffer(run.vertices),
                self.memory.index_lists.block_buffer(run.indices),
            ) else {
                continue;
            };
            let Some(set) = compact.pair(quads, orders) else {
                continue;
            };
            ip.bind_set(4, set, &[]);
            draw_sorted_run::<P>(ip, commands, stride, run, indirect.sorted_commands_of(run));
        }
        // Set 4 holds other buffers now than the terrain's quads.
        self.recording.quads.set(None);
        true
    }

    /// The translucent sections as gathered multi-draws (see
    /// [`crate::cull::indirect`]), far to near; whether it drew them.
    fn draw_sorted_multi(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        view_proj: Mat4,
        light: &DrawLight,
    ) -> bool {
        use crate::pack::prelude::DrawKind;
        let pass = self.pack_pipeline(
            Mode::TranslucentTerrain,
            DrawKind::BlocksMulti,
            self.pipes().translucent_terrain_indirect,
        );
        let (Some(indirect), Some(pass)) = (&self.cull.indirect, pass) else {
            return false;
        };
        if !indirect.sorted_ready() || indirect.sorted_compact() {
            return false;
        }
        let runs = indirect.sorted_runs();
        if runs.is_empty() {
            return true;
        }
        let Some((commands, set)) = indirect.sorted(self.frames.current) else {
            return false;
        };
        if !self.bind_world_pipeline(ip, world.atlas, pass) {
            return false;
        }
        self.recording.stage.set(17);
        let stride = indirect.stride();
        ip.bind_set(2, &set, &[]);
        self.push_world(ip, view_proj, Vec3::ZERO, &light.fogged(FogInput::Chunk));
        for run in runs {
            let (Some(vertices), Some(indices)) = (
                self.memory.meshes.block_buffer(run.vertices),
                self.memory.index_lists.block_buffer(run.indices),
            ) else {
                continue;
            };
            self.bind_vertices(ip, vertices);
            InPassOf::bind_index_buffer(ip, indices, 0, run.kind);
            let known = indirect.sorted_commands_of(run);
            if indirect.multi() {
                draw_sorted_run::<P>(ip, commands, stride, run, known);
            } else {
                draw_one_by_one::<P>(ip, known);
            }
        }
        // What follows draws through the shared quad indices again.
        InPassOf::bind_index_buffer(ip, self.memory.meshes.index_buffer(), 0, IndexType::U16);
        true
    }

    /// Between the culling's two phases: ends the render pass, picks phase
    /// 2's draws against what phase 1 drew (see [`crate::cull::occlusion`]),
    /// and starts the pass again on top of it.
    fn cull_terrain(&self, view_proj: Mat4, pass: &mut ScenePass<'_, '_, P::B>) {
        self.gpu_timer.close_pass_in(pass.in_pass());
        pass.end();
        self.resolve_scene_depth(pass);
        if let (Some(occlusion), Some(indirect)) = (&self.cull.occlusion, &self.cull.indirect) {
            let draws = (indirect.gathered(), indirect.run_count());
            self.gpu_timer.pass(pass.recording(), "occlusion");
            occlusion.record_cull(pass.recording(), self.frames.current, draws, &view_proj);
            self.gpu_timer.mark(pass.recording(), "occlusion");
        }
        let start = crate::PassStart::ResumeKeep;
        let target = self.scene_target(pass.image_index);
        pass.begin(start, &Into::Scene(target, [0.0; 4]));
        self.set_full_view(pass.in_pass());
        self.recording.forget_all();
    }

    /// The quad meshes of `mode`'s pass as multi-draws, gathered before the
    /// frame (see [`crate::cull::indirect`]), from `phase`'s commands.
    fn draw_terrain_multi(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        world: &WorldDraw,
        mode: Mode,
        view_proj: Mat4,
        light: &DrawLight,
        phase: Phase,
    ) {
        let Some(indirect) = &self.cull.indirect else {
            return;
        };
        let pass = match mode {
            Mode::Solid => Pass::Solid,
            Mode::Opaque => Pass::Cutout,
            _ => return,
        };
        let (Some(set), Some(commands)) = (
            indirect.set(self.frames.current),
            indirect.commands(self.frames.current),
        ) else {
            return;
        };
        if !self.bind_terrain_pass(ip, world.atlas, mode) {
            return;
        }
        ip.bind_set(2, &set, &[]);
        // Culled, each phase draws what the GPU packed for it (see `occlusion.rs`).
        let packed = self
            .recording
            .occluding
            .get()
            .then(|| (indirect.run_start(pass), phase));
        for (i, &run) in indirect.runs(pass).iter().enumerate() {
            let packed = packed.map(|(start, phase)| (start + i.wrapping_as::<u32>(), phase));
            self.flush_run(ip, commands, (view_proj, light), run, packed);
        }
    }

    /// Draws a run of [`Self::draw_terrain_multi`] from `commands`: as
    /// gathered, or what the culling packed of it, given the run's place
    /// among all and the phase.
    fn flush_run(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        commands: crate::BufOf<P>,
        (view_proj, light): (Mat4, &DrawLight),
        run: Run,
        packed: Option<(u32, Phase)>,
    ) {
        let Run {
            block,
            first,
            count,
        } = run;
        let (Some(indirect), Some(buffer)) = (
            &self.cull.indirect,
            self.memory.quad_meshes.block_buffer(block),
        ) else {
            return;
        };
        self.bind_quads(ip, buffer);
        self.push_world(ip, view_proj, Vec3::ZERO, light);
        let at = [0.0; 4];
        ip.push_bytes(
            pipeline::world::OFFSET_AT,
            pipeline::push_constant_bytes(&at, pipeline::world::OFFSET_SIZE),
        );
        self.recording.offset.set(None);
        if !indirect.multi() {
            draw_one_by_one::<P>(ip, indirect.commands_of(run));
            return;
        }
        let stride = indirect.stride();
        let counts = indirect.counts(self.frames.current);
        match (packed, counts) {
            (Some((run, phase)), Some(counts)) => {
                let start = indirect.phase_start(phase) + first;
                let at = (2 * run + phase as u32) * 4;
                ip.draw_indexed_indirect_count(
                    commands,
                    u64::from(start) * u64::from(stride),
                    counts,
                    u64::from(at),
                    count,
                    stride,
                );
            }
            _ => ip.draw_indexed_indirect(
                commands,
                u64::from(first) * u64::from(stride),
                count,
                stride,
            ),
        }
    }

    /// Draws `quads` of a terrain quad mesh with the bound terrain pass.
    pub(crate) fn draw_terrain_quads(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        mesh: QuadMeshId,
        (mvp, offset): (Mat4, Vec3),
        light: &DrawLight,
        quads: &std::ops::Range<u32>,
    ) {
        let Some(slot) = self.memory.quad_meshes.slot(mesh.0) else {
            return;
        };
        let (buffer, base) = self.memory.quad_meshes.location(slot);
        self.bind_quads(ip, buffer);
        self.push_world(ip, mvp, offset, light);
        for (first, n) in quad_draws(quads, slot.count) {
            ip.draw_indexed(n * 6, 1, 0, corner_offset(base + first), 0);
        }
    }

    /// Draws a vertex mesh through its index list with the bound world
    /// pass; whether it bound that list.
    fn draw_sorted_mesh(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        (vertices, indices): (MeshId, IndexMeshId),
        (mvp, offset): (Mat4, Vec3),
        light: &DrawLight,
        bound: &mut Option<(crate::BufOf<P>, IndexType)>,
    ) -> bool {
        let (Some(mesh), Some(list)) = (
            self.memory.meshes.slot(vertices.0),
            self.memory.index_lists.slot(indices.0),
        ) else {
            return false;
        };
        let (vertex_buffer, base) = self.memory.meshes.location(mesh);
        let (index_buffer, words) = self.memory.index_lists.location(list);
        let (kind, first) = if wide_indices(mesh.count) {
            (IndexType::U32, words)
        } else {
            (IndexType::U16, words * 2)
        };
        self.bind_vertices(ip, vertex_buffer);
        let wanted = (index_buffer, kind);
        if bound.replace(wanted) != Some(wanted) {
            InPassOf::bind_index_buffer(ip, index_buffer, 0, kind);
        }
        self.push_world(ip, mvp, offset, light);
        ip.draw_indexed(mesh.count / 4 * 6, 1, first, base.wrapping_as::<i32>(), 0);
        true
    }

    /// Binds mesh buffer `buffer` as the terrain shader's quads (set 4).
    pub(crate) fn bind_quads(&self, ip: &mut crate::PassOf<'_, '_, P>, buffer: crate::BufOf<P>) {
        if self.recording.quads.replace(Some(buffer)) == Some(buffer) {
            return;
        }
        let Some(set) = self.memory.quad_sets.get(buffer) else {
            return;
        };
        ip.bind_set(4, set, &[]);
    }
}

/// Runs up to this long are drawn one by one: far to near the blocks
/// alternate, so most hold a draw or two, and an indirect draw costs more
/// than a plain one (on Direct3D 12 several times as much).
const SHORT_RUN: usize = 4;

/// `run` of the translucent `commands`, which the CPU knows as `known`.
fn draw_sorted_run<P: crate::Platform>(
    ip: &mut crate::PassOf<'_, '_, P>,
    commands: crate::BufOf<P>,
    stride: u32,
    run: &crate::cull::indirect::SortedRun,
    known: &[crate::cull::indirect::DrawCommand],
) {
    if known.len() <= SHORT_RUN {
        draw_one_by_one::<P>(ip, known);
    } else {
        let offset = u64::from(run.first) * u64::from(stride);
        ip.draw_indexed_indirect(commands, offset, run.count, stride);
    }
}

/// Gathered `commands` without multi-draws: one draw each, its first
/// instance as the multi-draw would give it.
fn draw_one_by_one<P: crate::Platform>(
    ip: &mut crate::PassOf<'_, '_, P>,
    commands: &[crate::cull::indirect::DrawCommand],
) {
    for c in commands {
        ip.draw_indexed(
            c.index_count,
            c.instance_count,
            c.first_index,
            c.vertex_offset,
            c.first_instance,
        );
    }
}
