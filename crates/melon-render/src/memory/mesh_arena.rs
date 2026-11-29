//! Where terrain and entity meshes live on the GPU: blocks of majestix-vk
//! [`Arena`]s, each a buffer meshes take ranges of.
//!
//! A block the CPU maps (VRAM with resizable BAR, unified memory, host
//! memory) is written into directly as a mesh is placed; any other is
//! copied into from a staging buffer at the start of the next frame. A
//! freed range is reused only once the frames that drew it are done, so
//! no write waits.

use ash::vk;
use majestix_vk::{
    Arena, Barriers, Buffer, BufferDesc, Frame, MemoryBarrier, MemoryUse, Priority, Range, Recording,
    Scope, Staging,
};
use numerobis::elem::Pod;

use melon_world::mesh::QUAD_INDICES;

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
pub const QUADS_PER_DRAW: u32 = 1 << 14;

/// What an arena's elements are.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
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
pub struct Slot {
    block: u32,
    /// First element in the block.
    offset: u32,
    /// Elements: vertices or quads.
    pub count: u32,
}

impl Slot {
    /// The block the mesh is in and its first element there.
    pub fn place(self) -> (u32, u32) {
        (self.block, self.offset)
    }
}

pub struct MeshArena<T: Pod> {
    device: majestix_vk::Device,
    /// How blocks are bound.
    usage: vk::BufferUsageFlags,
    /// Where blocks go: VRAM the CPU maps when it maps all of it.
    memory: MemoryUse,
    /// Elements of the largest block.
    block_elements: u32,
    /// Elements of the first block.
    min_elements: u32,
    /// By [`Slot::block`]; `None` where an empty block went, so the indices
    /// of the others stay put.
    blocks: Vec<Option<Arena<T>>>,
    /// Buffers of blocks that went, for the caller to drop what it keeps
    /// per buffer (descriptor sets).
    destroyed: Vec<vk::Buffer>,
    /// By `MeshId`; `None` for a free id.
    slots: Vec<Option<Slot>>,
    free_ids: Vec<usize>,
    staging: Staging,
    /// [`QUAD_INDICES`] for [`QUADS_PER_DRAW`] quads, for vertex meshes.
    index: Option<majestix_vk::Buffer>,
}

impl<T: Pod> MeshArena<T> {
    /// An arena for `T`s of `kind`, its blocks in `memory`.
    ///
    /// # Errors
    ///
    /// Out of memory (the quad index buffer).
    pub fn new(
        device: &majestix_vk::Device,
        queue: &majestix_vk::Queue,
        frames: &majestix_vk::Frames,
        kind: Kind,
        memory: MemoryUse,
    ) -> anyhow::Result<Self> {
        let index = if kind == Kind::Vertices {
            let indices: Vec<u16> = (0..QUADS_PER_DRAW)
                .flat_map(|q| QUAD_INDICES.map(|i| (q * 4) as u16 + i))
                .collect();
            let desc = BufferDesc {
                // Every indexed draw reads it.
                priority: Priority::High,
                ..BufferDesc::new(
                    std::mem::size_of_val(indices.as_slice()) as u64,
                    vk::BufferUsageFlags::INDEX_BUFFER,
                    MemoryUse::Device,
                )
            };
            Some(device.create_buffer_init(queue, &desc, &indices)?)
        } else {
            None
        };
        Ok(Self {
            device: device.clone(),
            usage: match kind {
                Kind::Vertices | Kind::Instances => vk::BufferUsageFlags::VERTEX_BUFFER,
                Kind::Quads => vk::BufferUsageFlags::STORAGE_BUFFER,
                // The compact translucent quads' shader reads their orders.
                Kind::Indices => {
                    vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::STORAGE_BUFFER
                }
            },
            memory,
            block_elements: (BLOCK_BYTES / size_of::<T>() as u64) as u32,
            min_elements: (MIN_BLOCK_BYTES / size_of::<T>() as u64).max(1) as u32,
            blocks: Vec::new(),
            destroyed: Vec::new(),
            slots: Vec::new(),
            free_ids: Vec::new(),
            staging: Staging::new(device, frames, STAGING_KEPT, STAGING_MIN),
            index,
        })
    }

    /// The shared quad index buffer.
    ///
    /// # Panics
    ///
    /// For an arena made without one.
    pub fn index_buffer(&self) -> Buffer {
        self.index.expect("an arena with quad indices")
    }

    /// The mesh's slot; `None` for a free id or an empty mesh, which has
    /// nothing to draw and no block.
    pub fn slot(&self, id: usize) -> Option<Slot> {
        self.slots
            .get(id)
            .copied()
            .flatten()
            .filter(|slot| slot.count > 0)
    }

    /// Every block's buffer.
    #[cfg(test)]
    pub fn buffers(&self) -> impl Iterator<Item = vk::Buffer> + '_ {
        self.blocks.iter().flatten().map(|block| block.buffer().raw())
    }

    /// Every block's buffer, the layer's handle.
    pub fn handles(&self) -> impl Iterator<Item = majestix_vk::Buffer> + '_ {
        self.blocks.iter().flatten().map(Arena::buffer)
    }

    /// Buffers of the blocks that went since the last call.
    pub fn take_destroyed(&mut self) -> Vec<vk::Buffer> {
        std::mem::take(&mut self.destroyed)
    }

    /// The buffer a slot is in and its first element there.
    pub fn location(&self, slot: Slot) -> (Buffer, u32) {
        let block = self.blocks[slot.block as usize]
            .as_ref()
            .expect("a live mesh's block is kept");
        (block.buffer(), slot.offset)
    }

    /// Block `block`'s buffer, while it lives.
    pub fn block_buffer(&self, block: u32) -> Option<Buffer> {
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
    pub fn usage(&self) -> (u64, u64) {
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
    pub fn upload(&mut self, elements: &[T]) -> anyhow::Result<usize> {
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
            let (block, range) = match found {
                Some(found) => found,
                None => {
                    let capacity = count.max(self.next_capacity());
                    let mut arena = Arena::new(
                        &self.device,
                        capacity,
                        self.usage,
                        self.memory,
                        Priority::Normal,
                    )?;
                    let range = arena.alloc(elements).expect("a new block fits its mesh");
                    let index = match self.blocks.iter().position(Option::is_none) {
                        Some(index) => {
                            self.blocks[index] = Some(arena);
                            index
                        }
                        None => {
                            self.blocks.push(Some(arena));
                            self.blocks.len() - 1
                        }
                    };
                    (index, range)
                }
            };
            Slot {
                block: u32::try_from(block)?,
                offset: range.offset,
                count,
            }
        };
        let id = match self.free_ids.pop() {
            Some(id) => {
                self.slots[id] = Some(slot);
                id
            }
            None => {
                self.slots.push(Some(slot));
                self.slots.len() - 1
            }
        };
        Ok(id)
    }

    /// Frees a mesh; its space is reused once no frame in flight can draw it.
    pub fn free(&mut self, id: usize) {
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
        self.blocks.iter().flatten().map(Arena::pending_bytes).sum()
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
            if let Some(block) = self.blocks[i].take() {
                self.destroyed.push(block.buffer().raw());
                // Retires its buffer as it drops.
            }
        }
        while self.blocks.last().is_some_and(Option::is_none) {
            self.blocks.pop();
        }
    }
}

/// What the frame does with every arena alike, whatever its elements.
pub(crate) trait Uploads {
    /// Whether copies are queued.
    fn has_copies(&self) -> bool;

    /// Room in this frame's staging buffer for the queued copies: done
    /// before the frame acquires an image, so running out of memory skips
    /// the frame instead of breaking it halfway.
    fn prepare(&mut self, frame: &Frame<'_>) -> anyhow::Result<()>;

    /// Lets go of empty blocks and records the queued copies; whether
    /// there were any.
    fn record(&mut self, frame: &Frame<'_>, rec: &mut Recording<'_>) -> bool;

    /// The frame [`Self::record`] recorded into was submitted: its copies
    /// are done with. Until then they stay queued, so a frame that fails
    /// after recording them doesn't leave meshes drawn that were never
    /// filled (whose garbage quads index past the quad table).
    fn submitted(&mut self);
}

impl<T: Pod> Uploads for MeshArena<T> {
    fn has_copies(&self) -> bool {
        self.pending_bytes() > 0
    }

    fn prepare(&mut self, frame: &Frame<'_>) -> anyhow::Result<()> {
        Ok(self.staging.prepare(frame, self.pending_bytes())?)
    }

    fn record(&mut self, frame: &Frame<'_>, rec: &mut Recording<'_>) -> bool {
        self.release_empty();
        let mut recorded = false;
        for block in self.blocks.iter_mut().flatten() {
            recorded |= block.record(frame, rec, &mut self.staging);
        }
        recorded
    }

    fn submitted(&mut self) {
        for block in self.blocks.iter_mut().flatten() {
            block.submitted();
        }
    }
}

/// Records every arena's copies, between the barriers they share: after
/// what the last frames read, before what this one reads.
pub(crate) fn record_all(
    frame: &Frame<'_>,
    rec: &mut Recording<'_>,
    arenas: &mut [&mut dyn Uploads],
) {
    const DRAWN: vk::PipelineStageFlags2 = vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::VERTEX_ATTRIBUTE_INPUT.as_raw()
            | vk::PipelineStageFlags2::INDEX_INPUT.as_raw()
            | vk::PipelineStageFlags2::VERTEX_SHADER.as_raw(),
    );
    const READ: vk::AccessFlags2 = vk::AccessFlags2::from_raw(
        vk::AccessFlags2::VERTEX_ATTRIBUTE_READ.as_raw()
            | vk::AccessFlags2::INDEX_READ.as_raw()
            | vk::AccessFlags2::SHADER_READ.as_raw(),
    );
    let copy = |access| Scope::new(vk::PipelineStageFlags2::COPY, access);
    if !arenas.iter().any(|a| a.has_copies()) {
        for arena in arenas {
            arena.record(frame, rec);
        }
        return;
    }
    rec.barrier(&Barriers {
        memory: &[MemoryBarrier {
            src: Scope::new(DRAWN, vk::AccessFlags2::NONE),
            dst: copy(vk::AccessFlags2::NONE),
        }],
        ..Barriers::default()
    });
    let mut recorded = false;
    for arena in arenas {
        recorded |= arena.record(frame, rec);
    }
    if recorded {
        rec.barrier(&Barriers {
            memory: &[MemoryBarrier {
                src: copy(vk::AccessFlags2::TRANSFER_WRITE),
                dst: Scope::new(DRAWN, READ),
            }],
            ..Barriers::default()
        });
    }
}
