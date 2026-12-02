//! Where terrain and entity meshes live on the GPU: blocks of the
//! backend's [`Arena`]s, each a buffer meshes take ranges of.
//!
//! A block the CPU maps (VRAM with resizable BAR, unified memory, host
//! memory) is written into directly as a mesh is placed; any other is
//! copied into from a staging buffer at the start of the next frame. A
//! freed range is reused only once the frames that drew it are done, so
//! no write waits.

use majestix_core::arena::Range;
use majestix_core::backend::{Arena, Backend, Barrier, Device, Recording, Staging};
use majestix_core::desc::{Access, BufferUsage, Memory, Priority};
use numerobis::elem::Pod;

use melon_world::mesh::QUAD_INDICES;
use miraculix::cast::Cast;

/// Bytes of the largest arena block (a mesh past it gets one its size).
const BLOCK_BYTES: u64 = 64 << 20;
/// Bytes of the first block; each next one is as big as the live ones
/// together, up to [`BLOCK_BYTES`]: an arena that holds little (lines,
/// particles, the index lists) keeps little.
const MIN_BLOCK_BYTES: u64 = 1 << 20;
/// A staging buffer up to this size is kept however little of it is used.
const STAGING_KEPT: usize = 4 << 20;
/// The smallest staging buffer.
const STAGING_MIN: usize = 1 << 20;
/// Quads one indexed draw can reach with `u16` indices.
pub(crate) const QUADS_PER_DRAW: u32 = 1 << 14;

/// What an arena's elements are.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Vertices, read as vertex input.
    Vertices,
    /// Terrain quads, read by the shader as a storage buffer.
    Quads,
    /// Read as vertex input per instance.
    Instances,
    /// Index lists of sorted vertex meshes ([`quad_index_list`](melon_world::mesh::quad_index_list)).
    Indices,
}

/// Where one mesh sits. Small, since gathering the terrain's draws reads
/// one per draw from all over the slot table.
#[derive(Clone, Copy)]
pub(crate) struct Slot {
    block: u32,
    /// First element in the block.
    offset: u32,
    /// Elements: vertices or quads.
    pub count: u32,
}

impl Slot {
    /// The block the mesh is in and its first element there.
    pub(crate) fn place(self) -> (u32, u32) {
        (self.block, self.offset)
    }
}

/// The arena's buffers are `B`'s; Vulkan's until every user is generic.
pub(crate) struct MeshArena<T: Pod, B: Backend = majestix_vk::Vulkan> {
    device: B::Device,
    /// How blocks are bound.
    usage: BufferUsage,
    /// Where blocks go: VRAM the CPU maps when it maps all of it.
    memory: Memory,
    /// Elements of the largest block.
    block_elements: u32,
    /// Elements of the first block.
    min_elements: u32,
    /// By [`Slot::block`]; `None` where an empty block went, so the indices
    /// of the others stay put.
    blocks: Vec<Option<B::Arena<T>>>,
    /// By `MeshId`; `None` for a free id.
    slots: Vec<Option<Slot>>,
    free_ids: Vec<usize>,
    staging: B::Staging,
    /// [`QUAD_INDICES`] for [`QUADS_PER_DRAW`] quads, for vertex meshes:
    /// an arena of its own, filled by the first frame's copies.
    index: Option<B::Arena<u16>>,
}

impl<T: Pod, B: Backend> MeshArena<T, B> {
    /// An arena for `T`s of `kind`, its blocks in `memory`.
    ///
    /// # Errors
    ///
    /// Out of memory (the quad index buffer).
    pub(crate) fn new(
        device: &B::Device,
        frames: &B::Frames,
        kind: Kind,
        memory: Memory,
    ) -> anyhow::Result<Self> {
        let index = if kind == Kind::Vertices {
            let indices: Vec<u16> = (0..QUADS_PER_DRAW)
                .flat_map(|q| QUAD_INDICES.map(|i| (q * 4).wrapping_as::<u16>() + i))
                .collect();
            // Every indexed draw reads it.
            let mut index = device.create_arena::<u16>(
                indices.len().wrapping_as::<u32>(),
                BufferUsage::INDEX,
                Memory::Device,
                Priority::High,
            )?;
            index.alloc(&indices).expect("a new arena fits its indices");
            Some(index)
        } else {
            None
        };
        Ok(Self {
            device: device.clone(),
            usage: match kind {
                // A shader pack's model prelude reads a quad's corners.
                Kind::Vertices => BufferUsage::VERTEX | BufferUsage::STORAGE,
                Kind::Instances => BufferUsage::VERTEX,
                Kind::Quads => BufferUsage::STORAGE,
                // The compact translucent quads' shader reads their orders.
                Kind::Indices => BufferUsage::INDEX | BufferUsage::STORAGE,
            },
            memory,
            block_elements: (BLOCK_BYTES / size_of::<T>() as u64).wrapping_as::<u32>(),
            min_elements: (MIN_BLOCK_BYTES / size_of::<T>() as u64)
                .max(1)
                .wrapping_as::<u32>(),
            blocks: Vec::new(),
            slots: Vec::new(),
            free_ids: Vec::new(),
            staging: device.create_staging(frames, STAGING_KEPT, STAGING_MIN),
            index,
        })
    }

    /// The shared quad index buffer.
    ///
    /// # Panics
    ///
    /// For an arena made without one.
    pub(crate) fn index_buffer(&self) -> B::Buffer {
        self.index.as_ref().expect("an arena with quad indices").buffer()
    }

    /// The mesh's slot; `None` for a free id or an empty mesh, which has
    /// nothing to draw and no block.
    pub(crate) fn slot(&self, id: usize) -> Option<Slot> {
        self.slots
            .get(id)
            .copied()
            .flatten()
            .filter(|slot| slot.count > 0)
    }

    /// Every block's buffer.
    pub(crate) fn handles(&self) -> impl Iterator<Item = B::Buffer> + '_ {
        self.blocks.iter().flatten().map(Arena::buffer)
    }

    /// The buffer a slot is in and its first element there.
    pub(crate) fn location(&self, slot: Slot) -> (B::Buffer, u32) {
        let block = self.blocks[slot.block as usize]
            .as_ref()
            .expect("a live mesh's block is kept");
        (block.buffer(), slot.offset)
    }

    /// Block `block`'s buffer, while it lives.
    pub(crate) fn block_buffer(&self, block: u32) -> Option<B::Buffer> {
        self.blocks
            .get(block as usize)
            .and_then(Option::as_ref)
            .map(Arena::buffer)
    }

    /// Whether the slot's block is mapped, so uploads into it are written
    /// directly.
    #[cfg(test)]
    pub(crate) fn written_directly(&self, slot: Slot) -> bool {
        self.blocks[slot.block as usize]
            .as_ref()
            .is_some_and(Arena::is_mapped)
    }

    /// Bytes of a block of the usual size.
    #[cfg(test)]
    pub(crate) fn block_bytes(&self) -> u64 {
        u64::from(self.block_elements) * size_of::<T>() as u64
    }

    /// Total and used bytes of the blocks, for F3.
    pub(crate) fn usage(&self) -> (u64, u64) {
        let (total, free) = self
            .blocks
            .iter()
            .flatten()
            .fold((0u64, 0u64), |(total, free), b| {
                (
                    total + u64::from(b.capacity()),
                    free + u64::from(b.free_len()),
                )
            });
        let size = size_of::<T>() as u64;
        (total * size, (total - free) * size)
    }

    /// Places `elements` in a block and writes them there, or queues their
    /// copy; returns the mesh's id.
    ///
    /// # Errors
    ///
    /// Out of memory for a new block, or more elements than a `u32` counts.
    pub(crate) fn upload(&mut self, elements: &[T]) -> anyhow::Result<usize> {
        let count = u32::try_from(elements.len())?;
        let slot = if count == 0 {
            Slot {
                block: 0,
                offset: 0,
                count: 0,
            }
        } else {
            let found = self
                .blocks
                .iter_mut()
                .enumerate()
                .find_map(|(i, block)| Some((i, block.as_mut()?.alloc(elements)?)));
            let (block, range) = if let Some(found) = found {
                found
            } else {
                let capacity = count.max(self.next_capacity());
                let mut arena =
                    self.device
                        .create_arena::<T>(capacity, self.usage, self.memory, Priority::Normal)?;
                let range = arena.alloc(elements).expect("a new block fits its mesh");
                let index = if let Some(index) = self.blocks.iter().position(Option::is_none) {
                    self.blocks[index] = Some(arena);
                    index
                } else {
                    self.blocks.push(Some(arena));
                    self.blocks.len() - 1
                };
                (index, range)
            };
            Slot {
                block: u32::try_from(block)?,
                offset: range.offset,
                count,
            }
        };
        let id = if let Some(id) = self.free_ids.pop() {
            self.slots[id] = Some(slot);
            id
        } else {
            self.slots.push(Some(slot));
            self.slots.len() - 1
        };
        Ok(id)
    }

    /// Frees a mesh; its space is reused once no frame in flight can draw it.
    pub(crate) fn free(&mut self, id: usize) {
        if let Some(slot) = self.slots.get_mut(id).and_then(Option::take) {
            self.free_ids.push(id);
            if slot.count > 0
                && let Some(block) = &mut self.blocks[slot.block as usize]
            {
                block.free(Range {
                    offset: slot.offset,
                    len: slot.count,
                });
            }
        }
    }

    /// Elements of the next block: as many as the live blocks hold, from
    /// [`MIN_BLOCK_BYTES`] up to [`BLOCK_BYTES`], so the arena doubles.
    fn next_capacity(&self) -> u32 {
        let live: u64 = self
            .blocks
            .iter()
            .flatten()
            .map(|block| u64::from(block.capacity()))
            .sum();
        let grown = live.clamp(u64::from(self.min_elements), u64::from(self.block_elements));
        u32::try_from(grown).expect("at most a block's elements")
    }

    /// Bytes the queued copies take in staging.
    fn pending_bytes(&self) -> usize {
        self.blocks.iter().flatten().map(Arena::pending_bytes).sum::<usize>()
            + self.index.as_ref().map_or(0, Arena::pending_bytes)
    }

    /// Lets go of the blocks left empty, all but the largest one up to the
    /// usual size: a spare, so meshes that come and go (entities, a column
    /// at the edge of the render distance) don't allocate and free a block
    /// over and over. A block is empty once the frames that drew from it
    /// are done.
    fn release_empty(&mut self) {
        let unused: Vec<(usize, u32)> = self
            .blocks
            .iter_mut()
            .enumerate()
            .filter_map(|(i, block)| {
                let block = block.as_mut()?;
                block.is_unused().then(|| (i, block.capacity()))
            })
            .collect();
        let spare = unused
            .iter()
            .filter(|&&(_, capacity)| capacity <= self.block_elements)
            .max_by_key(|&&(i, capacity)| (capacity, std::cmp::Reverse(i)))
            .map(|&(i, _)| i);
        for (i, _) in unused {
            if Some(i) == spare {
                continue;
            }
            // Retires its buffer as it drops.
            self.blocks[i] = None;
        }
        while self.blocks.last().is_some_and(Option::is_none) {
            self.blocks.pop();
        }
    }
}

/// What the frame does with every arena alike, whatever its elements.
pub(crate) trait Uploads<B: Backend> {
    /// Whether copies are queued.
    fn has_copies(&self) -> bool;

    /// Room in this frame's staging buffer for the queued copies: done
    /// before the frame acquires an image, so running out of memory skips
    /// the frame instead of breaking it halfway.
    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()>;

    /// Lets go of empty blocks and records the queued copies; whether
    /// there were any.
    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool;

    /// The frame [`Self::record`] recorded into was submitted: its copies
    /// are done with. Until then they stay queued, so a frame that fails
    /// after recording them doesn't leave meshes drawn that were never
    /// filled (whose garbage quads index past the quad table).
    fn submitted(&mut self);
}

impl<T: Pod, B: Backend> Uploads<B> for MeshArena<T, B> {
    fn has_copies(&self) -> bool {
        self.pending_bytes() > 0
    }

    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        Ok(self.staging.prepare(frame, self.pending_bytes())?)
    }

    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool {
        self.release_empty();
        let mut recorded = false;
        if let Some(index) = &mut self.index {
            recorded |= index.record(frame, rec, &mut self.staging);
        }
        for block in self.blocks.iter_mut().flatten() {
            recorded |= block.record(frame, rec, &mut self.staging);
        }
        recorded
    }

    fn submitted(&mut self) {
        if let Some(index) = &mut self.index {
            index.submitted();
        }
        for block in self.blocks.iter_mut().flatten() {
            block.submitted();
        }
    }
}

/// Records every arena's copies, between the barriers they share: after
/// what the last frames read, before what this one reads.
pub(crate) fn record_all<B: Backend>(
    frame: &B::Frame<'_>,
    rec: &mut B::Recording<'_>,
    arenas: &mut [Option<&mut dyn Uploads<B>>],
) {
    const DRAWN: Access = Access::VERTEX_READ
        .with(Access::INDEX_READ)
        .with(Access::STORAGE_READ);
    if !arenas.iter().flatten().any(|a| a.has_copies()) {
        for arena in arenas.iter_mut().flatten() {
            arena.record(frame, rec);
        }
        return;
    }
    rec.barrier(&[Barrier::memory(DRAWN, Access::COPY_WRITE)]);
    let mut recorded = false;
    for arena in arenas.iter_mut().flatten() {
        recorded |= arena.record(frame, rec);
    }
    if recorded {
        rec.barrier(&[Barrier::memory(Access::COPY_WRITE, DRAWN)]);
    }
}
