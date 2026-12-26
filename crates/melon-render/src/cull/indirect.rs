//! The terrain's quad draws as indirect multi-draws, and the translucent
//! sections' sorted index lists the same way. Gathered on every device:
//! without multi-draws (the GL floor) the commands are drawn one by one,
//! each with its `firstInstance`, so the shaders find the offsets as they
//! do in a multi-draw and the push constants stay as they are for a whole
//! run (a push per draw costs GL a constant buffer switch, ~2 µs of GPU
//! time each).

use majestix_core::backend::{
    Backend, Barrier, Buffer as _, Device as _, Frame as _, IndirectLayout, Mapped as _,
    Recording as _, Slot,
};
use majestix_core::desc::{
    Access, BindingKind, BufferCopy, BufferDesc, BufferUsage, Format, LayoutEntry,
};
use numerobis::elem::Pod;

use crate::memory::mesh_arena::{self, MeshArena};
use crate::memory::quad_table::Pull;
use crate::{ChunkDraw, SectionDraw, ShadowDraw, TerrainMesh, WorldDraw};
use melon_world::mesh::{TerrainQuad, WorldVertex, wide_indices};
use melon_world::translucent_quad::TranslucentQuad;
use miraculix::cast::Cast;

/// `VkDrawIndexedIndirectCommand` as a `Pod` (ash's own type can't be one here).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DrawCommand {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub vertex_offset: i32,
    pub first_instance: u32,
}

const _: () = assert!(std::mem::size_of::<DrawCommand>() == 20);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for DrawCommand {}

/// A draw after its first vertex and first instance, as Direct3D reads it
/// below shader model 6.8 ([`IndirectLayout::WITH_BASES`]).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct BasedCommand {
    base_vertex: i32,
    base_instance: u32,
    draw: DrawCommand,
}

const _: () = assert!(std::mem::size_of::<BasedCommand>() == 28);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for BasedCommand {}

impl From<DrawCommand> for BasedCommand {
    fn from(draw: DrawCommand) -> Self {
        Self {
            base_vertex: draw.vertex_offset,
            base_instance: draw.first_instance,
            draw,
        }
    }
}

/// Bytes of one `VkDrawIndexedIndirectCommand`.
#[cfg(test)]
pub(crate) const COMMAND_SIZE: u32 = 20;
/// Bytes of one section offset: a `vec4`.
const OFFSET_SIZE: u32 = 16;
/// Bytes of one draw's [`Gathered::bounds`]: a `vec4`.
const BOUNDS_SIZE: u32 = 16;
/// A [`Gathered::bounds`] slot for a draw that is never culled.
pub(crate) const NO_SLOT: u32 = u32::MAX;
/// Draws a frame's buffers hold at first.
const MIN_DRAWS: u32 = 4096;

/// A buffer the CPU writes and the GPU reads, of one frame slot, once
/// [`DrawBuffers::prepare`] made one; retired as it drops.
struct Mapped<B: Backend>(Option<B::Mapped<u8>>);

impl<B: Backend> Default for Mapped<B> {
    fn default() -> Self {
        Self(None)
    }
}

impl<B: Backend> Mapped<B> {
    fn new(device: &B::Device, slot: Slot, size: u64, usage: BufferUsage) -> anyhow::Result<Self> {
        let mapped = device.create_mapped_for::<u8>(slot, usize::try_from(size)?, usage)?;
        Ok(Self(Some(mapped)))
    }

    /// The buffer; `None` before the first [`DrawBuffers::prepare`].
    fn handle(&self) -> Option<B::Buffer> {
        self.0.as_ref().map(majestix_core::backend::Mapped::buffer)
    }

    /// A set binding all of its `vec4`s at binding 0 as `pull` reads
    /// them, and the view that binds through (kept in `views`).
    fn set(
        &self,
        device: &B::Device,
        pull: Pull,
        views: &mut Vec<B::TexelView>,
    ) -> anyhow::Result<Option<B::BindSet>> {
        let Some(mapped) = &self.0 else {
            return Ok(None);
        };
        let at = (mapped.buffer(), u64::try_from(mapped.len())?);
        let (set, view) = pull.bind_as::<B>(device, at, Format::Rgba32Sfloat)?;
        views.extend(view);
        Ok(Some(set))
    }

    /// Writes `values` at byte `offset` in `frame`'s range.
    fn write<V: Pod>(&mut self, frame: &B::Frame<'_>, offset: usize, values: &[V]) {
        if let Some(mapped) = &mut self.0 {
            let bytes = numerobis::elem::as_bytes(values);
            let mut range = mapped.write(frame);
            range[offset..offset + bytes.len()].copy_from_slice(bytes);
        }
    }

    /// Writes `commands` from the start of `frame`'s range, as `layout`
    /// has them.
    fn write_commands(
        &mut self,
        frame: &B::Frame<'_>,
        layout: IndirectLayout,
        commands: &[DrawCommand],
    ) {
        if layout.prefix == 0 {
            self.write(frame, 0, commands);
        } else if let Some(mapped) = &mut self.0 {
            let mut range = mapped.write(frame);
            let (places, _) = range.as_chunks_mut::<{ size_of::<BasedCommand>() }>();
            for (place, &command) in places.iter_mut().zip(commands) {
                place.copy_from_slice(numerobis::elem::as_bytes(&[BasedCommand::from(command)]));
            }
        }
    }
}

/// A buffer the frame's compute shaders write, after what the CPU gathered
/// at its front. Mapped where shaders write what the CPU maps; else VRAM,
/// the CPU's part copied in ([`DrawBuffers::record_uploads`]).
struct Written<B: Backend> {
    front: Mapped<B>,
    vram: Option<B::Buffer>,
    /// Bytes of the front this frame wrote.
    len: u64,
}

impl<B: Backend> Default for Written<B> {
    fn default() -> Self {
        Self {
            front: Mapped::default(),
            vram: None,
            len: 0,
        }
    }
}

impl<B: Backend> Written<B> {
    /// `size` bytes, of which the CPU writes `front` at most.
    fn new(
        device: &B::Device,
        slot: Slot,
        (size, front): (u64, u64),
        usage: BufferUsage,
    ) -> anyhow::Result<Self> {
        if device.shaders_write_mapped() {
            return Ok(Self {
                front: Mapped::new(device, slot, size, usage)?,
                ..Self::default()
            });
        }
        let front = if front == 0 {
            Mapped::default()
        } else {
            Mapped::new(device, slot, front, BufferUsage::COPY_SRC)?
        };
        let desc = BufferDesc::new(size, usage | BufferUsage::COPY_DST);
        Ok(Self {
            front,
            vram: Some(device.create_buffer(&desc)?),
            len: 0,
        })
    }

    /// The buffer the GPU reaches.
    fn handle(&self) -> Option<B::Buffer> {
        self.vram.or_else(|| self.front.handle())
    }

    /// What [`DrawBuffers::record_uploads`] copies this frame.
    fn copy(&self) -> Option<(B::Buffer, B::Buffer, BufferCopy)> {
        let region = BufferCopy {
            src_offset: 0,
            dst_offset: 0,
            size: self.len,
        };
        (self.len > 0).then_some((self.front.handle()?, self.vram?, region))
    }

    /// The front written with `bytes` bytes by `write`.
    fn fill(&mut self, bytes: u64, write: impl FnOnce(&mut Mapped<B>)) {
        self.len = bytes;
        write(&mut self.front);
    }
}

/// One frame in flight's buffers and the set binding them.
struct FrameDraws<B: Backend> {
    /// The gathered draws, then room for the occlusion culling to pack
    /// phase 1's and phase 2's (see [`Phase`]).
    commands: Written<B>,
    offsets: Written<B>,
    bounds: Written<B>,
    /// For the occlusion culling, per draw and phase: whether it is drawn.
    keep: Written<B>,
    /// Each run's first draw and length, solid runs first.
    run_table: Mapped<B>,
    /// Per run, phase 1's and phase 2's draw counts.
    counts: Written<B>,
    /// The layers `expand.comp` expands, and where each one's draws go.
    entries: Mapped<B>,
    capacity: u32,
    set: Option<B::BindSet>,
    /// The translucent sections' commands and offsets, and the set
    /// binding the offsets.
    sorted: Mapped<B>,
    sorted_offsets: Mapped<B>,
    sorted_capacity: u32,
    sorted_set: Option<B::BindSet>,
    /// The views the sets bind the offsets through on the GL floor, and
    /// the sorted offsets' apart: retired by hand as they are replaced.
    views: Vec<B::TexelView>,
    sorted_views: Vec<B::TexelView>,
}

impl<B: Backend> Default for FrameDraws<B> {
    fn default() -> Self {
        Self {
            commands: Written::default(),
            offsets: Written::default(),
            bounds: Written::default(),
            keep: Written::default(),
            run_table: Mapped::default(),
            counts: Written::default(),
            entries: Mapped::default(),
            capacity: 0,
            set: None,
            sorted: Mapped::default(),
            sorted_offsets: Mapped::default(),
            sorted_capacity: 0,
            sorted_set: None,
            views: Vec::new(),
            sorted_views: Vec::new(),
        }
    }
}

impl<B: Backend> FrameDraws<B> {
    /// The buffers in VRAM, which go by hand.
    fn take_vram(&mut self) -> impl Iterator<Item = B::Buffer> {
        [
            &mut self.commands,
            &mut self.offsets,
            &mut self.bounds,
            &mut self.keep,
            &mut self.counts,
        ]
        .map(|written| written.vram.take())
        .into_iter()
        .flatten()
    }
}

/// The buffers [`DrawBuffers::culling_buffers`] hands out.
#[derive(Clone, Copy)]
pub(crate) struct CullingBuffers<B: Backend> {
    pub commands: B::Buffer,
    pub bounds: B::Buffer,
    pub keep: B::Buffer,
    pub runs: B::Buffer,
    pub counts: B::Buffer,
}

/// Which of the occlusion culling's packed copies of the commands a
/// multi-draw reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    First,
    Second,
}

pub(crate) struct DrawBuffers<B: Backend> {
    device: B::Device,
    /// How the shaders read the offsets.
    pull: Pull,
    /// The device draws the commands as multi-draws; else one by one.
    multi: bool,
    /// How the commands lie in their buffers.
    layout: IndirectLayout,
    frames: Vec<FrameDraws<B>>,
    /// The frame's draws, gathered before its slot is free.
    gathered: Gathered,
}

impl<B: Backend> Drop for DrawBuffers<B> {
    /// The views and what lies in VRAM go by hand; the mapped buffers and
    /// the sets retire as they drop.
    fn drop(&mut self) {
        for frame in &mut self.frames {
            for buffer in frame.take_vram() {
                self.device.retire_buffer(buffer);
            }
            for view in frame.views.drain(..).chain(frame.sorted_views.drain(..)) {
                self.device.retire_texel_view(view);
            }
        }
    }
}

/// Draws in a row from one block of the quad arena: one
/// `cmd_draw_indexed_indirect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pub block: u32,
    pub first: u32,
    pub count: u32,
}

/// Translucent draws in a row from one block of the vertex arena and one of
/// the index lists: one `cmd_draw_indexed_indirect`, in their far to near
/// order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SortedRun {
    pub vertices: u32,
    pub indices: u32,
    pub kind: majestix_core::desc::IndexType,
    pub first: u32,
    pub count: u32,
}

/// The arenas the gathered draws are found in: quads, vertices, index
/// lists, compact translucent quads.
pub(crate) type Arenas<'a, B> = (
    &'a MeshArena<TerrainQuad, B>,
    &'a MeshArena<WorldVertex, B>,
    &'a MeshArena<u32, B>,
    &'a MeshArena<TranslucentQuad, B>,
);

/// The terrain passes that draw indirect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    Solid,
    Cutout,
}

/// A frame's multi-draws, gathered on the CPU while the GPU may still read
/// the frame slot's buffers, and copied in whole once it can't.
#[derive(Default)]
struct Gathered {
    commands: Vec<DrawCommand>,
    offsets: Vec<[f32; 4]>,
    /// Per draw: its section's lowest corner relative to the camera's block,
    /// and its occlusion slot as `f32` bits ([`NO_SLOT`] for none).
    bounds: Vec<[f32; 4]>,
    runs: [Vec<Run>; 2],
    /// One pass's draws before they are grouped by block: (block's
    /// place among `blocks`, command, offset, bounds).
    pending: Vec<(u32, DrawCommand, [f32; 3], [f32; 4])>,
    blocks: Vec<u32>,
    /// [`Self::finish`]'s draws per buffer, then where each buffer's go.
    places: Vec<u32>,
    /// [`gather_sections`]' draws per quad block, solid and cutout, then
    /// where each one's go.
    section_places: Vec<[u32; 2]>,
    /// The world's [`crate::WorldDraw::section_slots`].
    slots: u32,
    /// The [`SectionDraw`]s as `expand.comp` reads them: the word, and
    /// where its draws start. They follow the gathered `commands`.
    entries: Vec<[u32; 2]>,
    /// The draws, gathered and expanded.
    total: u32,
    /// The camera's block.
    eye: glam::IVec3,
    /// The translucent draws as multi-draws; `sorted_ready` once they hold
    /// the whole translucent list.
    sorted: Vec<DrawCommand>,
    sorted_offsets: Vec<[f32; 4]>,
    sorted_runs: Vec<SortedRun>,
    sorted_ready: bool,
    /// The translucent draws are compact quads: two offsets per draw, the
    /// second its first quad and order entry.
    sorted_compact: bool,
    /// A shader pack's shadow camera's compact translucent sections, as runs
    /// over `sorted` after the camera's own: the camera's runs hold only its
    /// sections.
    shadow_runs: Vec<SortedRun>,
}

impl Gathered {
    fn clear(&mut self) {
        self.commands.clear();
        self.offsets.clear();
        self.bounds.clear();
        self.slots = 0;
        self.entries.clear();
        self.total = 0;
        self.sorted.clear();
        self.sorted_offsets.clear();
        self.sorted_runs.clear();
        self.sorted_ready = false;
        self.sorted_compact = false;
        self.shadow_runs.clear();
        for runs in &mut self.runs {
            runs.clear();
        }
    }

    /// Queues a draw of the pass being gathered.
    fn queue(&mut self, block: u32, command: DrawCommand, offset: [f32; 3], bounds: [f32; 4]) {
        let place = if let Some(place) = self.blocks.iter().position(|&b| b == block) {
            place
        } else {
            self.blocks.push(block);
            self.blocks.len() - 1
        };
        self.pending
            .push((place.wrapping_as::<u32>(), command, offset, bounds));
    }

    /// Ends pass `pass`: its draws, grouped by block (in the order the
    /// blocks first came) so each block is one run, each group still in
    /// the order the draws came (near to far). A counting sort: each draw is
    /// written once, straight to its place.
    fn finish(&mut self, pass: Pass) {
        let places = &mut self.places;
        places.clear();
        places.resize(self.blocks.len(), 0);
        for &(place, ..) in &self.pending {
            places[place as usize] += 1;
        }
        let base = self.commands.len().wrapping_as::<u32>();
        let mut first = base;
        for (place, &block) in places.iter_mut().zip(&self.blocks) {
            let count = std::mem::replace(place, first);
            if count > 0 {
                self.runs[pass as usize].push(Run {
                    block,
                    first,
                    count,
                });
            }
            first += count;
        }
        let total = self.pending.len();
        let new_len = self.commands.len() + total;
        self.commands.resize(new_len, DrawCommand::default());
        self.offsets.resize(new_len, [0.0; 4]);
        self.bounds.resize(new_len, [0.0; 4]);
        for &(place, command, offset, bounds) in &self.pending {
            let at = &mut places[place as usize];
            let index = *at;
            *at += 1;
            // `terrain.vert` finds the draw's offset by it.
            self.commands[index as usize] = DrawCommand {
                first_instance: index,
                ..command
            };
            self.offsets[index as usize] = [offset[0], offset[1], offset[2], 0.0];
            self.bounds[index as usize] = bounds;
        }
        self.pending.clear();
        self.blocks.clear();
    }

    /// One draw at the end of pass `pass`, joining its last run if it can.
    #[cfg(test)]
    fn push(
        &mut self,
        pass: Pass,
        block: u32,
        command: DrawCommand,
        offset: [f32; 3],
        bounds: [f32; 4],
    ) {
        let index = self.commands.len().wrapping_as::<u32>();
        // `terrain.vert` finds the draw's offset by it.
        self.commands.push(DrawCommand {
            first_instance: index,
            ..command
        });
        self.offsets.push([offset[0], offset[1], offset[2], 0.0]);
        self.bounds.push(bounds);
        let runs = &mut self.runs[pass as usize];
        match runs.last_mut() {
            Some(run) if run.block == block && run.first + run.count == index => run.count += 1,
            _ => runs.push(Run {
                block,
                first: index,
                count: 1,
            }),
        }
    }
}

/// The draws of quad mesh slot `count` quads long that cover `range`, one per
/// [`mesh_arena::QUADS_PER_DRAW`] quads: `(first quad, quads)`.
pub(crate) fn quad_draws(
    range: &std::ops::Range<u32>,
    count: u32,
) -> impl Iterator<Item = (u32, u32)> {
    let end = range.end.min(count);
    (range.start..end)
        .step_by(mesh_arena::QUADS_PER_DRAW as usize)
        .map(move |first| (first, (end - first).min(mesh_arena::QUADS_PER_DRAW)))
}

/// The `vertexOffset` that makes `gl_VertexIndex` count corners from quad `quad`.
pub(crate) fn corner_offset(quad: u32) -> i32 {
    (quad * 4).wrapping_as::<i32>()
}

/// The offsets' set: one storage buffer.
pub(crate) const LAYOUT: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::Storage,
}];

impl<B: Backend> DrawBuffers<B> {
    /// No buffers yet: [`Self::prepare`] makes them per slot as draws come.
    /// `multi`: the device draws multi-draws.
    pub(crate) fn new(device: &B::Device, frames: usize, multi: bool) -> Self {
        Self {
            device: device.clone(),
            pull: Pull::of::<B>(device),
            multi,
            layout: device.indirect_layout(),
            gathered: Gathered::default(),
            frames: (0..frames).map(|_| FrameDraws::default()).collect(),
        }
    }

    /// Room for `draws` draws in `frame`'s slot, once its last frame is done.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn prepare(&mut self, frame: &B::Frame<'_>, draws: u32) -> anyhow::Result<()> {
        self.prepare_sorted(frame)?;
        let slot = frame.slot();
        let device = &self.device;
        let draws_slot = &mut self.frames[slot.index as usize];
        // Made at once, so the set the draws bind is there with no draws too.
        if draws <= draws_slot.capacity && draws_slot.capacity > 0 {
            return Ok(());
        }
        let mut old_views = std::mem::take(&mut draws_slot.views);
        for buffer in draws_slot.take_vram() {
            device.retire_buffer(buffer);
        }
        let capacity = draws.next_power_of_two().max(MIN_DRAWS);
        let storage = BufferUsage::STORAGE;
        let offsets = self.pull.usage() | storage;
        let indirect = BufferUsage::INDIRECT | storage;
        let capacity_64 = u64::from(capacity);
        let command = u64::from(self.layout.indexed_stride());
        let mapped = |size, usage| Mapped::new(device, slot, size, usage);
        let written = |size, front, usage| Written::new(device, slot, (size, front), usage);
        let per_draw = |size: u32, usage| {
            let size = capacity_64 * u64::from(size);
            written(size, size, usage)
        };
        // The old buffers retire as they are replaced, and their set with them.
        *draws_slot = FrameDraws {
            commands: written(3 * capacity_64 * command, capacity_64 * command, indirect)?,
            keep: written(2 * capacity_64 * 4, 0, storage)?,
            run_table: mapped(capacity_64 * 8, storage)?,
            counts: written(2 * capacity_64 * 4, 0, indirect)?,
            // Each expanded layer has a draw at least.
            entries: mapped(capacity_64 * 8, storage)?,
            offsets: per_draw(OFFSET_SIZE, offsets)?,
            bounds: per_draw(BOUNDS_SIZE, storage)?,
            capacity,
            set: None,
            views: Vec::new(),
            ..std::mem::take(draws_slot)
        };
        // What the old set bound through goes with it.
        for view in std::mem::take(&mut old_views) {
            device.retire_texel_view(view);
        }
        draws_slot.set = if let Some(vram) = draws_slot.offsets.vram {
            let at = (vram, vram.size());
            let (set, view) = self.pull.bind_as::<B>(device, at, Format::Rgba32Sfloat)?;
            draws_slot.views.extend(view);
            Some(set)
        } else {
            let front = &draws_slot.offsets.front;
            front.set(device, self.pull, &mut draws_slot.views)?
        };
        Ok(())
    }

    /// Room for the gathered translucent draws in `frame`'s slot.
    fn prepare_sorted(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        let draws = self.gathered.sorted.len().wrapping_as::<u32>();
        let slot = frame.slot();
        let device = &self.device;
        let draws_slot = &mut self.frames[slot.index as usize];
        if draws <= draws_slot.sorted_capacity && draws_slot.sorted_capacity > 0 {
            return Ok(());
        }
        let capacity_64 = u64::from(draws.next_power_of_two().max(MIN_DRAWS));
        draws_slot.sorted = Mapped::new(
            device,
            slot,
            capacity_64 * u64::from(self.layout.indexed_stride()),
            BufferUsage::INDIRECT,
        )?;
        // Two per draw for compact quads.
        draws_slot.sorted_offsets = Mapped::new(
            device,
            slot,
            capacity_64 * u64::from(OFFSET_SIZE) * 2,
            self.pull.usage() | BufferUsage::STORAGE,
        )?;
        draws_slot.sorted_capacity = capacity_64.wrapping_as::<u32>();
        for view in draws_slot.sorted_views.drain(..) {
            device.retire_texel_view(view);
        }
        draws_slot.sorted_set =
            draws_slot
                .sorted_offsets
                .set(device, self.pull, &mut draws_slot.sorted_views)?;
        Ok(())
    }

    /// Whether the translucent list was gathered whole into
    /// [`Self::sorted_runs`], so they draw it in its order.
    pub(crate) fn sorted_ready(&self) -> bool {
        self.gathered.sorted_ready
    }

    /// Whether those runs are compact quads (a run's `vertices` and
    /// `indices` the blocks of its quads and orders).
    pub(crate) fn sorted_compact(&self) -> bool {
        self.gathered.sorted_compact
    }

    /// The translucent multi-draws, far to near.
    pub(crate) fn sorted_runs(&self) -> &[SortedRun] {
        &self.gathered.sorted_runs
    }

    /// The shadow pass's compact translucent multi-draws, through the same
    /// buffers as [`Self::sorted_runs`].
    pub(crate) fn shadow_runs(&self) -> &[SortedRun] {
        &self.gathered.shadow_runs
    }

    /// Frame `frame`'s translucent commands, and the set binding their
    /// offsets; `None` before [`Self::prepare`] made them.
    pub(crate) fn sorted(&self, frame: usize) -> Option<(B::Buffer, B::BindSet)> {
        let slot = &self.frames[frame];
        slot.sorted.handle().zip(slot.sorted_set.clone())
    }

    /// The set binding frame `frame`'s offsets.
    pub(crate) fn set(&self, frame: usize) -> Option<B::BindSet> {
        self.frames[frame].set.clone()
    }

    /// The commands buffer of frame `frame`, for the indirect draws.
    pub(crate) fn commands(&self, frame: usize) -> Option<B::Buffer> {
        self.frames[frame].commands.handle()
    }

    /// Frame `frame`'s buffers the occlusion culling reads and writes.
    pub(crate) fn culling_buffers(&self, frame: usize) -> Option<CullingBuffers<B>> {
        let slot = &self.frames[frame];
        Some(CullingBuffers {
            commands: slot.commands.handle()?,
            bounds: slot.bounds.handle()?,
            keep: slot.keep.handle()?,
            runs: slot.run_table.handle()?,
            counts: slot.counts.handle()?,
        })
    }

    /// Where `phase`'s packed commands start, in commands.
    pub(crate) fn phase_start(&self, phase: Phase) -> u32 {
        self.gathered() * (phase as u32 + 1)
    }

    /// The runs both passes draw.
    pub(crate) fn run_count(&self) -> u32 {
        self.gathered
            .runs
            .iter()
            .map(Vec::len)
            .sum::<usize>()
            .wrapping_as::<u32>()
    }

    /// Where pass `pass`'s runs start among [`Self::run_count`].
    pub(crate) fn run_start(&self, pass: Pass) -> u32 {
        (self.gathered.runs[..pass as usize]
            .iter()
            .map(Vec::len)
            .sum::<usize>())
        .wrapping_as::<u32>()
    }

    /// The frame's draw counts, for `cmd_draw_indexed_indirect_count`.
    pub(crate) fn counts(&self, frame: usize) -> Option<B::Buffer> {
        self.frames[frame].counts.handle()
    }

    /// One past the highest occlusion slot the gathered draws use.
    pub(crate) fn slots(&self) -> u32 {
        self.gathered.slots
    }

    /// Gathers the quad meshes of `world`'s solid and cutout passes and its
    /// translucent sections, and the compact ones of `shadow`'s, before the
    /// frame's slot is free: it reads only the CPU's own state.
    pub(crate) fn gather(
        &mut self,
        (world, shadow): (&WorldDraw, Option<&ShadowDraw>),
        (meshes, vertices, indices, compact): Arenas<'_, B>,
    ) {
        let gathered = &mut self.gathered;
        gathered.clear();
        gathered.slots = world.section_slots;
        gathered.eye = world.eye.floor().as_ivec3();
        for (pass, chunks) in [(Pass::Solid, &world.chunks), (Pass::Cutout, &world.cutout)] {
            gather_pass(gathered, pass, world, chunks, meshes);
        }
        gathered.total = gathered.commands.len().wrapping_as::<u32>();
        gather_sections(gathered, &world.sections);
        gather_sorted(gathered, world, vertices, indices);
        gather_compact(gathered, world, compact, indices);
        if let Some(shadow) = shadow {
            gather_shadow_compact(gathered, (world, &shadow.translucent), compact, indices);
        }
    }

    /// Forgets what was gathered, for a frame without a world.
    pub(crate) fn clear(&mut self) {
        self.gathered.clear();
    }

    /// How many draws were gathered and are expanded, the room [`Self::prepare`] needs.
    pub(crate) fn gathered(&self) -> u32 {
        self.gathered.total
    }

    /// The layers `expand.comp` expands this frame, and the camera's block.
    pub(crate) fn expanding(&self) -> (u32, glam::IVec3) {
        (
            self.gathered.entries.len().wrapping_as::<u32>(),
            self.gathered.eye,
        )
    }

    /// Frame `frame`'s buffers `expand.comp` reads and writes.
    pub(crate) fn expand_buffers(&self, frame: usize) -> crate::cull::expand::ExpandBuffers<B> {
        let slot = &self.frames[frame];
        crate::cull::expand::ExpandBuffers {
            entries: slot.entries.handle(),
            commands: slot.commands.handle(),
            offsets: slot.offsets.handle(),
            bounds: slot.bounds.handle(),
        }
    }

    /// The runs pass `pass` draws.
    pub(crate) fn runs(&self, pass: Pass) -> &[Run] {
        &self.gathered.runs[pass as usize]
    }

    /// Bytes from one command to the next in their buffers.
    pub(crate) fn stride(&self) -> u32 {
        self.layout.indexed_stride()
    }

    /// Copies what [`Self::upload`] gathered into VRAM, where the buffers
    /// lie there. Outside a render pass, before the expansion and the draws.
    pub(crate) fn record_uploads(&self, frame: usize, rec: &mut B::Recording<'_>) {
        let slot = &self.frames[frame];
        let copies = [&slot.commands, &slot.offsets, &slot.bounds];
        let mut any = false;
        for (from, to, region) in copies.into_iter().filter_map(Written::copy) {
            rec.copy_buffer(from, to, &[region]);
            any = true;
        }
        if any {
            rec.barrier(&[Barrier::memory(
                Access::COPY_WRITE,
                Access::STORAGE_WRITE | Access::STORAGE_READ | Access::INDIRECT_READ,
            )]);
        }
    }

    /// Whether the commands are drawn as multi-draws; else one by one,
    /// from [`Self::commands_of`] and [`Self::sorted_commands_of`].
    pub(crate) fn multi(&self) -> bool {
        self.multi
    }

    /// The gathered commands of `run`, as the CPU holds them.
    pub(crate) fn commands_of(&self, run: Run) -> &[DrawCommand] {
        let from = run.first as usize;
        self.gathered
            .commands
            .get(from..from + run.count as usize)
            .unwrap_or_default()
    }

    /// The gathered translucent commands of `run`, as the CPU holds them.
    pub(crate) fn sorted_commands_of(&self, run: &SortedRun) -> &[DrawCommand] {
        let from = run.first as usize;
        self.gathered
            .sorted
            .get(from..from + run.count as usize)
            .unwrap_or_default()
    }

    /// Copies what was gathered into `frame`'s buffers, made big enough
    /// by [`Self::prepare`]. With `culling`, also what the occlusion
    /// culling reads of them.
    pub(crate) fn upload(&mut self, frame: &B::Frame<'_>, culling: bool) {
        let slot = &mut self.frames[frame.slot().index as usize];
        let gathered = &self.gathered;
        let capacity = slot.capacity as usize;
        if capacity == 0 {
            return;
        }
        debug_assert!(gathered.total as usize <= capacity, "prepared too small");
        let count = gathered.commands.len().min(capacity);
        let expanded = gathered.entries.len().min(capacity);
        // Drawn one by one, the commands stay on the CPU (`commands_of`).
        if self.multi {
            let commands = &gathered.commands[..count];
            let bytes = commands.len() as u64 * u64::from(self.layout.indexed_stride());
            slot.commands.fill(bytes, |front| {
                front.write_commands(frame, self.layout, commands);
            });
            slot.entries.write(frame, 0, &gathered.entries[..expanded]);
            let sorted = gathered.sorted.len().min(slot.sorted_capacity as usize);
            slot.sorted
                .write_commands(frame, self.layout, &gathered.sorted[..sorted]);
        }
        let offsets = &gathered.offsets[..count];
        slot.offsets.fill(size_of_val(offsets) as u64, |front| {
            front.write(frame, 0, offsets);
        });
        let offsets = gathered
            .sorted_offsets
            .len()
            .min(2 * slot.sorted_capacity as usize);
        slot.sorted_offsets
            .write(frame, 0, &gathered.sorted_offsets[..offsets]);
        if !culling {
            slot.bounds.len = 0;
            return;
        }
        let runs: Vec<[u32; 2]> = gathered
            .runs
            .iter()
            .flatten()
            .take(capacity)
            .map(|run| [run.first, run.count])
            .collect();
        slot.run_table.write(frame, 0, &runs);
        let bounds = &gathered.bounds[..count];
        slot.bounds.fill(size_of_val(bounds) as u64, |front| {
            front.write(frame, 0, bounds);
        });
    }
}

/// Each pass's expanded layers after the gathered draws, grouped by quad
/// block (in block order) so each block is one run, near to far within;
/// each entry learns where its draws start.
fn gather_sections(gathered: &mut Gathered, sections: &[SectionDraw]) {
    // Both layers at once: one read of the list counts each block's draws,
    // a second places the entries, solid ones first. Per layer it was read
    // twice for each, its misses the render thread's (~5 % of it, flying).
    let places = &mut gathered.section_places;
    places.clear();
    let mut cutouts = 0;
    for section in sections {
        let block = usize::from(section.block);
        if places.len() <= block {
            places.resize(block + 1, [0; 2]);
        }
        let layer = usize::from(section.cutout());
        places[block][layer] += u32::from(section.draws);
        cutouts += layer;
    }
    let mut first = gathered.total;
    for (pass, layer) in [(Pass::Solid, 0), (Pass::Cutout, 1)] {
        for (block, place) in places.iter_mut().enumerate() {
            let count = std::mem::replace(&mut place[layer], first);
            if count == 0 {
                continue;
            }
            gathered.runs[pass as usize].push(Run {
                block: block.wrapping_as::<u32>(),
                first,
                count,
            });
            first += count;
        }
    }
    gathered.total = first;
    let start = gathered.entries.len();
    gathered.entries.resize(start + sections.len(), [0; 2]);
    let mut next = [start, start + sections.len() - cutouts];
    for section in sections {
        let layer = usize::from(section.cutout());
        let at = &mut places[usize::from(section.block)][layer];
        gathered.entries[next[layer]] = [section.word, *at];
        next[layer] += 1;
        *at += u32::from(section.draws);
    }
}

/// `world`'s translucent sections as multi-draws in their order (far to
/// near), each through its own sorted index list; a run per stretch that
/// shares its buffers. Only a list of sorted meshes alone is gathered.
fn gather_sorted<B: Backend>(
    gathered: &mut Gathered,
    world: &WorldDraw,
    vertices: &MeshArena<WorldVertex, B>,
    indices: &MeshArena<u32, B>,
) {
    let all_sorted = world
        .translucent
        .iter()
        .all(|chunk| matches!(chunk.mesh, TerrainMesh::Sorted { .. }));
    if !all_sorted {
        return;
    }
    for chunk in &world.translucent {
        let TerrainMesh::Sorted {
            vertices: mesh,
            indices: list,
        } = chunk.mesh
        else {
            continue;
        };
        let (Some(mesh), Some(list)) = (vertices.slot(mesh.0), indices.slot(list.0)) else {
            continue;
        };
        let (vertex_block, base) = mesh.place();
        let (index_block, words) = list.place();
        let (kind, first_index) = if wide_indices(mesh.count) {
            (majestix_core::desc::IndexType::U32, words)
        } else {
            (majestix_core::desc::IndexType::U16, words * 2)
        };
        let index = gathered.sorted.len().wrapping_as::<u32>();
        gathered.sorted.push(DrawCommand {
            index_count: mesh.count / 4 * 6,
            instance_count: 1,
            first_index,
            vertex_offset: base.wrapping_as::<i32>(),
            // `world.vert` finds the draw's offset by it.
            first_instance: index,
        });
        gathered
            .sorted_offsets
            .push(world.offset(chunk.origin).extend(0.0).to_array());
        match gathered.sorted_runs.last_mut() {
            Some(run)
                if (run.vertices, run.indices, run.kind) == (vertex_block, index_block, kind) =>
            {
                run.count += 1;
            }
            _ => gathered.sorted_runs.push(SortedRun {
                vertices: vertex_block,
                indices: index_block,
                kind,
                first: index,
                count: 1,
            }),
        }
    }
    gathered.sorted_ready = true;
}

/// `world`'s translucent sections of compact quads in their order (far to
/// near), each through its own order list and the shared quad indices, in
/// draws of [`mesh_arena::QUADS_PER_DRAW`] quads at most; a run per stretch
/// that shares its blocks. Only a list of compact meshes alone is gathered.
fn gather_compact<B: Backend>(
    gathered: &mut Gathered,
    world: &WorldDraw,
    quads: &MeshArena<TranslucentQuad, B>,
    orders: &MeshArena<u32, B>,
) {
    let all_compact = world
        .translucent
        .iter()
        .all(|chunk| matches!(chunk.mesh, TerrainMesh::Compact { .. }));
    if !all_compact || world.translucent.is_empty() {
        return;
    }
    for chunk in &world.translucent {
        push_compact(gathered, false, (world, chunk), quads, orders);
    }
    gathered.sorted_ready = true;
    gathered.sorted_compact = true;
}

/// The compact sections among `chunks` (a shader pack's shadow camera's) as
/// multi-draws in their order, after the camera's: [`Gathered::shadow_runs`].
/// The others draw one by one there.
fn gather_shadow_compact<B: Backend>(
    gathered: &mut Gathered,
    (world, chunks): (&WorldDraw, &[ChunkDraw]),
    quads: &MeshArena<TranslucentQuad, B>,
    orders: &MeshArena<u32, B>,
) {
    for chunk in chunks {
        push_compact(gathered, true, (world, chunk), quads, orders);
    }
}

/// `chunk`'s compact quads, if it has them, as draws of
/// [`mesh_arena::QUADS_PER_DRAW`] quads at most, into the camera's runs or
/// (`shadow`) the shadow pass's.
fn push_compact<B: Backend>(
    gathered: &mut Gathered,
    shadow: bool,
    (world, chunk): (&WorldDraw, &ChunkDraw),
    quads: &MeshArena<TranslucentQuad, B>,
    orders: &MeshArena<u32, B>,
) {
    let TerrainMesh::Compact { quads: id, order } = chunk.mesh else {
        return;
    };
    let (Some(mesh), Some(list)) = (quads.slot(id.0), orders.slot(order.0)) else {
        return;
    };
    let (quad_block, base) = mesh.place();
    let (order_block, words) = list.place();
    let origin = world.offset(chunk.origin).extend(0.0).to_array();
    let runs = if shadow {
        &mut gathered.shadow_runs
    } else {
        &mut gathered.sorted_runs
    };
    for (first, count) in quad_draws(&(0..mesh.count), mesh.count) {
        let index = gathered.sorted.len().wrapping_as::<u32>();
        gathered.sorted.push(DrawCommand {
            index_count: count * 6,
            instance_count: 1,
            first_index: 0,
            vertex_offset: corner_offset(first),
            // `translucent.vert` finds the draw's data by it.
            first_instance: index,
        });
        gathered.sorted_offsets.push(origin);
        gathered
            .sorted_offsets
            .push([f32::from_bits(base), f32::from_bits(words * 2), 0.0, 0.0]);
        match runs.last_mut() {
            Some(run) if (run.vertices, run.indices) == (quad_block, order_block) => {
                run.count += 1;
            }
            _ => runs.push(SortedRun {
                vertices: quad_block,
                indices: order_block,
                kind: majestix_core::desc::IndexType::U16,
                first: index,
                count: 1,
            }),
        }
    }
}

/// One pass's draws, in the order of `chunks`.
fn gather_pass<B: Backend>(
    gathered: &mut Gathered,
    pass: Pass,
    world: &WorldDraw,
    chunks: &[ChunkDraw],
    meshes: &MeshArena<TerrainQuad, B>,
) {
    for chunk in chunks {
        let TerrainMesh::Quads(id) = chunk.mesh else {
            continue;
        };
        // TODO(perf): a random read per draw from the arena's slot table
        // (~8 MB with every section loaded), a cache miss each. Could the
        // buffer and base go into `ChunkDraw` when culled, kept right across
        // arena moves by a generation number? (Prefetching a few draws ahead
        // measured no gain.)
        let Some(slot) = meshes.slot(id.0) else {
            continue;
        };
        let (block, base) = slot.place();
        let offset = world.offset(chunk.origin).to_array();
        let (bottom, cull_slot) = chunk.cull.map_or((0, NO_SLOT), |c| (c.bottom, c.slot));
        let bounds = [
            offset[0],
            offset[1] + bottom.nearest_as::<f32>(),
            offset[2],
            f32::from_bits(cull_slot),
        ];
        for (first, quads) in quad_draws(&chunk.range.into(), slot.count) {
            gathered.queue(
                block,
                DrawCommand {
                    index_count: quads * 6,
                    instance_count: 1,
                    first_index: 0,
                    vertex_offset: corner_offset(base + first),
                    first_instance: 0,
                },
                offset,
                bounds,
            );
        }
    }
    gathered.finish(pass);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command() -> DrawCommand {
        DrawCommand::default()
    }

    #[test]
    fn draws_from_one_buffer_in_a_row_are_one_run() {
        let (a, b) = (1, 2);
        let mut gathered = Gathered::default();
        for block in [a, a, b, a] {
            gathered.push(Pass::Solid, block, command(), [0.0; 3], [0.0; 4]);
        }
        gathered.push(Pass::Cutout, a, command(), [1.0, 2.0, 3.0], [4.0; 4]);
        let run = |block, first, count| Run {
            block,
            first,
            count,
        };
        assert_eq!(
            gathered.runs[Pass::Solid as usize],
            [run(a, 0, 2), run(b, 2, 1), run(a, 3, 1)]
        );
        // The cutout pass numbers on from the solid one, into the same buffers.
        assert_eq!(gathered.runs[Pass::Cutout as usize], [run(a, 4, 1)]);
        assert_eq!(gathered.offsets[4], [1.0, 2.0, 3.0, 0.0]);
        assert_eq!(gathered.bounds[4], [4.0; 4]);
    }

    #[test]
    fn a_pass_is_grouped_by_buffer_and_keeps_its_order_within() {
        let (a, b) = (1, 2);
        let mut gathered = Gathered::default();
        for (block, x) in [(a, 0.0), (b, 1.0), (a, 2.0), (b, 3.0), (a, 4.0)] {
            gathered.queue(block, command(), [x, 0.0, 0.0], [x; 4]);
        }
        gathered.finish(Pass::Solid);
        let run = |block, first, count| Run {
            block,
            first,
            count,
        };
        assert_eq!(
            gathered.runs[Pass::Solid as usize],
            [run(a, 0, 3), run(b, 3, 2)]
        );
        let xs: Vec<f32> = gathered.offsets.iter().map(|o| o[0]).collect();
        assert_eq!(xs, [0.0, 2.0, 4.0, 1.0, 3.0]);
        // The bounds go with their draws.
        let bounds: Vec<f32> = gathered.bounds.iter().map(|b| b[0]).collect();
        assert_eq!(bounds, xs);
    }

    /// The counting sort in `finish` against a stable sort by buffer with
    /// `push`, over two passes of draws from many buffers in random order.
    #[test]
    fn finishing_matches_a_stable_sort_by_buffer() {
        let mut seed = 0x2545_f491_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut gathered = Gathered::default();
        let mut expected = Gathered::default();
        for pass in [Pass::Solid, Pass::Cutout] {
            let mut draws = Vec::new();
            for i in 0..2000u32 {
                let block = 1 + (random() % 9) as u32;
                let command = DrawCommand {
                    index_count: 6 * (i + 1),
                    instance_count: 1,
                    first_index: 0,
                    vertex_offset: random().wrapping_as::<i32>() & 0xFFFF,
                    first_instance: 0,
                };
                let x = i.nearest_as::<f32>();
                draws.push((block, command, [x, 1.0, 2.0], [x, 3.0, 4.0, 5.0]));
                gathered.queue(block, command, [x, 1.0, 2.0], [x, 3.0, 4.0, 5.0]);
            }
            gathered.finish(pass);
            let mut order: Vec<u32> = Vec::new();
            for &(block, ..) in &draws {
                if !order.contains(&block) {
                    order.push(block);
                }
            }
            draws.sort_by_key(|&(block, ..)| order.iter().position(|&b| b == block));
            for (block, command, offset, bounds) in draws {
                expected.push(pass, block, command, offset, bounds);
            }
        }
        let fields = |c: &DrawCommand| {
            (
                c.index_count,
                c.instance_count,
                c.first_index,
                c.vertex_offset,
                c.first_instance,
            )
        };
        let commands = |g: &Gathered| g.commands.iter().map(fields).collect::<Vec<_>>();
        assert_eq!(commands(&gathered), commands(&expected));
        assert_eq!(gathered.offsets, expected.offsets);
        assert_eq!(gathered.bounds, expected.bounds);
        assert_eq!(gathered.runs, expected.runs);
        assert!(
            gathered
                .commands
                .iter()
                .enumerate()
                .all(|(i, c)| c.first_instance == i.wrapping_as::<u32>())
        );
    }

    /// Each pass's layers after the gathered draws, a run per block in block
    /// order, near to far within it; each entry knows where its draws start.
    #[test]
    fn expanded_layers_are_placed_by_block_after_the_gathered_draws() {
        let mut gathered = Gathered::default();
        gathered.queue(9, command(), [0.0; 3], [0.0; 4]);
        gathered.finish(Pass::Solid);
        gathered.total = gathered.commands.len().wrapping_as::<u32>();
        let draw = |slot, cutout, block, draws| SectionDraw::new(slot, cutout, 1, block, draws);
        let sections = [
            draw(0, false, 2, 3),
            draw(1, true, 0, 1),
            draw(2, false, 0, 2),
            draw(3, false, 2, 1),
            draw(4, true, 0, 4),
        ];
        gather_sections(&mut gathered, &sections);
        let entry = |s: SectionDraw, at| [s.word, at];
        // Solid: block 0 (slot 2) at 1, then block 2 (slots 0, 3) at 3;
        // cutout's block 0 (slots 1, 4) after.
        assert_eq!(
            gathered.entries,
            [
                entry(sections[0], 3),
                entry(sections[2], 1),
                entry(sections[3], 6),
                entry(sections[1], 7),
                entry(sections[4], 8),
            ]
        );
        let run = |block, first, count| Run {
            block,
            first,
            count,
        };
        assert_eq!(
            gathered.runs[Pass::Solid as usize][1..],
            [run(0, 1, 2), run(2, 3, 4)]
        );
        assert_eq!(gathered.runs[Pass::Cutout as usize], [run(0, 7, 5)]);
        assert_eq!(gathered.total, 12);
    }

    #[test]
    fn a_based_command_is_its_draw_after_its_bases() {
        let draw = DrawCommand {
            index_count: 6,
            instance_count: 1,
            first_index: 3,
            vertex_offset: -8,
            first_instance: 5,
        };
        let layout = IndirectLayout::WITH_BASES;
        let mut words = Vec::new();
        layout.push_indexed(&mut words, (6, 1), 3, -8, 5);
        let based = BasedCommand::from(draw);
        assert_eq!(size_of_val(&based), layout.indexed_stride() as usize);
        assert_eq!(
            numerobis::elem::as_bytes(&[based]),
            numerobis::elem::as_bytes(&words)
        );
    }

    #[test]
    fn a_long_mesh_is_cut_into_draws() {
        let per = mesh_arena::QUADS_PER_DRAW;
        let draws: Vec<_> = quad_draws(&(0..per * 2 + 3), per * 2 + 3).collect();
        assert_eq!(draws, [(0, per), (per, per), (per * 2, 3)]);
        // A range past the mesh stops at its end.
        assert_eq!(quad_draws(&(0..10), 4).collect::<Vec<_>>(), [(0, 4)]);
    }
}
