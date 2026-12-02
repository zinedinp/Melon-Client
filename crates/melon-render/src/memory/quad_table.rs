//! Every baked block quad's four corners, in one storage buffer the terrain shader reads.

use ash::vk;
use majestix_vk::{
    Binding, Buffer, BufferDesc, Descriptor, DescriptorSet, DescriptorSetLayout, MemoryUse,
    Priority, Write,
};

use crate::{QuadCorner, Renderer};
use melon_world::mesh::WorldVertex;

/// The table's buffer and the set binding it (set 1 of the terrain
/// pipelines); the layer's, retired when replaced.
pub(crate) struct QuadTable {
    buffer: Buffer,
    pub set: DescriptorSet,
}

/// The set layout of the table and of each mesh buffer's set: one storage
/// buffer for the vertex stage.
///
/// # Errors
///
/// Out of memory.
pub(crate) fn create_layout(device: &majestix_vk::Device) -> anyhow::Result<DescriptorSetLayout> {
    Ok(device.create_descriptor_set_layout(&[Binding {
        binding: 0,
        ty: vk::DescriptorType::STORAGE_BUFFER,
        count: 1,
        stages: vk::ShaderStageFlags::VERTEX,
    }])?)
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Uploads the baked quads' corners, four per quad in index order. A
    /// table it replaces retires: frames in flight still read it.
    ///
    /// # Errors
    ///
    /// When the buffer can't be allocated.
    pub fn set_quad_table(&mut self, corners: &[WorldVertex]) -> anyhow::Result<()> {
        let layer = &self.layer.device;
        let vertices = corners;
        let mut corners: Vec<QuadCorner> = vertices.iter().map(|&v| v.into()).collect();
        if corners.is_empty() {
            corners.push(QuadCorner::default());
        }
        let desc = BufferDesc {
            // Every terrain draw reads it.
            priority: Priority::High,
            ..BufferDesc::new(
                std::mem::size_of_val(corners.as_slice()) as u64,
                vk::BufferUsageFlags::STORAGE_BUFFER,
                MemoryUse::Device,
            )
        };
        let buffer = layer.create_buffer_init(&self.layer.queue, &desc, &corners)?;
        let set = layer.create_descriptor_set(
            self.memory.quad_sets.layout,
            &[Write::new(0, Descriptor::buffer(buffer))],
        );
        let set = match set {
            Ok(set) => set,
            Err(e) => {
                layer.retire(buffer);
                return Err(e.into());
            }
        };
        if let Some(old) = self.memory.quad_table.replace(QuadTable { buffer, set }) {
            layer.retire(old.set);
            layer.retire(old.buffer);
        }
        if let Some(compact) = &mut self.memory.compact {
            compact.set_table(&self.layer.queue, buffer, vertices)?;
        }
        Ok(())
    }
}

/// A set per terrain mesh buffer, binding it as storage (set 4). A set
/// goes stale with its buffer, which retires once no frame draws from it.
pub(crate) struct QuadSets {
    device: majestix_vk::Device,
    /// [`create_layout`]'s, which the table's set shares.
    pub layout: DescriptorSetLayout,
    sets: Vec<(Buffer, DescriptorSet)>,
}

impl QuadSets {
    pub(crate) fn new(device: &majestix_vk::Device, layout: DescriptorSetLayout) -> Self {
        Self {
            device: device.clone(),
            layout,
            sets: Vec::new(),
        }
    }

    /// Makes a set for each of `buffers` that has none yet, and drops the
    /// sets that went stale with their buffer.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn sync(&mut self, buffers: impl Iterator<Item = Buffer>) -> anyhow::Result<()> {
        let device = &self.device;
        self.sets.retain(|(_, set)| device.is_live(set));
        for buffer in buffers {
            if self.get(buffer).is_some() {
                continue;
            }
            let set = self
                .device
                .create_descriptor_set(self.layout, &[Write::new(0, Descriptor::buffer(buffer))])?;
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
    pub(crate) fn get(&self, buffer: Buffer) -> Option<DescriptorSet> {
        self.sets
            .iter()
            .find(|&&(b, _)| b == buffer)
            .map(|&(_, set)| set)
    }
}
