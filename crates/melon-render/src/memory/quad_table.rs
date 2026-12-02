//! Every baked block quad's four corners, in one storage buffer the terrain shader reads.

use majestix_core::backend::{Arena, Backend, Device, Resource, Staging};
use majestix_core::desc::{BindingKind, BufferUsage, LayoutEntry, Memory, Priority};
use melon_world::mesh::WorldVertex;
use numerobis::elem::Pod;

use crate::memory::mesh_arena::Uploads;
use crate::{QuadCorner, Renderer};
use miraculix::cast::Cast;

/// The set of the table and of each mesh buffer: one storage buffer.
pub(crate) const LAYOUT: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::Storage,
}];

/// [`LAYOUT`] as the sets are made with, for the pipelines made by hand:
/// the device keeps it.
///
/// # Errors
///
/// Out of memory.
pub(crate) fn create_layout(
    device: &majestix_vk::Device,
) -> anyhow::Result<majestix_vk::DescriptorSetLayout> {
    Ok(device.set_layout(&LAYOUT)?)
}

/// One buffer of `T`s, filled by the next frame's copies.
pub(crate) struct Filled<T: Pod, B: Backend = majestix_vk::Vulkan> {
    staging: B::Staging,
    arena: B::Arena<T>,
}

impl<T: Pod, B: Backend> Filled<T, B> {
    /// A buffer of `data`, usable as `usage`.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn new(
        device: &B::Device,
        frames: &B::Frames,
        data: &[T],
        usage: BufferUsage,
    ) -> anyhow::Result<Self> {
        let mut arena = device.create_arena::<T>(
            data.len().wrapping_as::<u32>(),
            usage,
            Memory::Device,
            Priority::Normal,
        )?;
        arena.alloc(data).expect("a new arena fits its data");
        Ok(Self {
            staging: device.create_staging(frames, 0, 4 * 1024),
            arena,
        })
    }

    pub(crate) fn buffer(&self) -> B::Buffer {
        self.arena.buffer()
    }
}

impl<T: Pod, B: Backend> Uploads<B> for Filled<T, B> {
    fn has_copies(&self) -> bool {
        self.arena.pending_bytes() > 0
    }

    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        Ok(self.staging.prepare(frame, self.arena.pending_bytes())?)
    }

    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool {
        self.arena.record(frame, rec, &mut self.staging)
    }

    fn submitted(&mut self) {
        self.arena.submitted();
    }
}

/// The table (set 1 of the terrain pipelines), filled by the next frame's
/// copies; a replaced one retires, frames in flight still read it.
pub(crate) struct QuadTable<B: Backend = majestix_vk::Vulkan> {
    staging: B::Staging,
    /// The corners and the set binding them; none before a world's.
    current: Option<(B::Arena<QuadCorner>, B::BindSet)>,
}

impl<B: Backend> QuadTable<B> {
    pub(crate) fn new(device: &B::Device, frames: &B::Frames) -> Self {
        Self {
            staging: device.create_staging(frames, 0, 64 * 1024),
            current: None,
        }
    }

    /// The set binding the table, once there is one.
    pub(crate) fn set(&self) -> Option<&B::BindSet> {
        self.current.as_ref().map(|(_, set)| set)
    }

    /// Replaces the table with `corners`; returns its buffer.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn replace(
        &mut self,
        device: &B::Device,
        corners: &[QuadCorner],
    ) -> anyhow::Result<B::Buffer> {
        // Every terrain draw reads it.
        let mut arena = device.create_arena::<QuadCorner>(
            corners.len().wrapping_as::<u32>(),
            BufferUsage::STORAGE,
            Memory::Device,
            Priority::High,
        )?;
        arena.alloc(corners).expect("a new arena fits its corners");
        let buffer = arena.buffer();
        let set = device.create_bind_set(
            &LAYOUT,
            &[(
                0,
                Resource::Storage {
                    buffer,
                    offset: 0,
                    size: std::mem::size_of_val(corners) as u64,
                },
            )],
        )?;
        // The old arena retires its buffer, and its set with it.
        self.current = Some((arena, set));
        Ok(buffer)
    }
}

impl<B: Backend> Uploads<B> for QuadTable<B> {
    fn has_copies(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|(arena, _)| arena.pending_bytes() > 0)
    }

    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        let bytes = self.current.as_ref().map_or(0, |(arena, _)| arena.pending_bytes());
        Ok(self.staging.prepare(frame, bytes)?)
    }

    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool {
        self.current
            .as_mut()
            .is_some_and(|(arena, _)| arena.record(frame, rec, &mut self.staging))
    }

    fn submitted(&mut self) {
        if let Some((arena, _)) = &mut self.current {
            arena.submitted();
        }
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Uploads the baked quads' corners, four per quad in index order, with
    /// the next frame. A table it replaces retires: frames in flight still
    /// read it.
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn set_quad_table(&mut self, corners: &[WorldVertex]) -> anyhow::Result<()> {
        let vertices = corners;
        let mut corners: Vec<QuadCorner> = vertices.iter().map(|&v| v.into()).collect();
        if corners.is_empty() {
            corners.push(QuadCorner::default());
        }
        let buffer = self
            .memory
            .quad_table
            .replace(&self.layer.device, &corners)?;
        if let Some(compact) = &mut self.memory.compact {
            compact.set_table(&self.layer.device, buffer, vertices)?;
        }
        Ok(())
    }
}

/// A set per terrain mesh buffer, binding it as storage (set 4). A set
/// goes stale with its buffer, which retires once no frame draws from it.
pub(crate) struct QuadSets<B: Backend = majestix_vk::Vulkan> {
    device: B::Device,
    sets: Vec<(B::Buffer, B::BindSet)>,
}

impl<B: Backend> QuadSets<B> {
    pub(crate) fn new(device: &B::Device) -> Self {
        Self {
            device: device.clone(),
            sets: Vec::new(),
        }
    }

    /// Makes a set for each of `buffers` that has none yet, and drops the
    /// sets that went stale with their buffer.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn sync(&mut self, buffers: impl Iterator<Item = B::Buffer>) -> anyhow::Result<()> {
        let device = &self.device;
        self.sets.retain(|(_, set)| device.is_live_set(set));
        for buffer in buffers {
            if self.get(buffer).is_some() {
                continue;
            }
            let size = majestix_core::backend::Buffer::size(&buffer);
            let set = self.device.create_bind_set(
                &LAYOUT,
                &[(0, Resource::Storage { buffer, offset: 0, size })],
            )?;
            self.sets.push((buffer, set));
        }
        Ok(())
    }

    /// How many sets there are.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.sets.len()
    }

    /// The set binding `buffer`.
    pub(crate) fn get(&self, buffer: B::Buffer) -> Option<&B::BindSet> {
        self.sets
            .iter()
            .find(|&&(b, _)| b == buffer)
            .map(|(_, set)| set)
    }
}
