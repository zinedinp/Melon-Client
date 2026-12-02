//! The translucent terrain as compact quads ([`TranslucentQuad`], 32 bytes
//! a quad and a `u16` of order, where the vertex path keeps 112 and 12):
//! what `shaders/translucent.vert` reads beside them. Set 1 holds the quad
//! table, each corner's exact UV and the water sprites; set 4 a block of
//! quads with a block of order lists, one set per pair the draws use.
//! On with the terrain's multi-draws, unless `MELON_NO_COMPACT_WATER=1`.

use ash::vk;
use majestix_vk::{
    Binding, Buffer, BufferDesc, Descriptor, DescriptorSet, DescriptorSetLayout, MemoryUse,
    Priority, Write,
};
use melon_world::fluid::FluidSprites;
use melon_world::mesh::WorldVertex;
use melon_world::translucent_quad::TranslucentQuad;

use crate::Renderer;
use miraculix::cast::Cast;

/// Whether the compact quads are wanted: unless `MELON_NO_COMPACT_WATER=1`.
pub(crate) fn wanted() -> bool {
    std::env::var_os("MELON_NO_COMPACT_WATER").is_none_or(|v| v != "1")
}

/// `n` storage buffers for the vertex stage, at bindings `0..n`.
fn storage_layout(device: &majestix_vk::Device, n: u32) -> anyhow::Result<DescriptorSetLayout> {
    let bindings: Vec<Binding> = (0..n)
        .map(|binding| Binding {
            binding,
            ty: vk::DescriptorType::STORAGE_BUFFER,
            count: 1,
            stages: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::COMPUTE,
        })
        .collect();
    Ok(device.create_descriptor_set_layout(&bindings)?)
}

/// Set 1's layout (table, UVs, sprites) and set 4's (quads, order).
///
/// # Errors
///
/// Out of memory.
pub(crate) fn create_layouts(
    device: &majestix_vk::Device,
) -> anyhow::Result<(DescriptorSetLayout, DescriptorSetLayout)> {
    Ok((storage_layout(device, 3)?, storage_layout(device, 2)?))
}

/// `translucent.vert`'s `Tables`: the water sprites and `c / 255` per byte.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Tables {
    pub sprites: [[f32; 4]; 3],
    pub unorm: [f32; 256],
}

// SAFETY: `repr(C)` of `f32` arrays: no padding, every bit pattern valid.
unsafe impl numerobis::elem::Pod for Tables {}

impl Tables {
    pub(crate) fn new(sprites: &FluidSprites) -> Self {
        Self {
            sprites: [
                sprites.water_still,
                sprites.water_flow,
                sprites.water_overlay,
            ],
            // As `R8G8B8A8_UNORM` converts: correctly rounded.
            unorm: std::array::from_fn(|c| c.nearest_as::<f32>() / 255.0),
        }
    }
}

/// What the compact quads' draws bind besides the arena.
pub(crate) struct Compact {
    device: majestix_vk::Device,
    pub tables_layout: DescriptorSetLayout,
    pub meshes_layout: DescriptorSetLayout,
    /// The quad table's buffer, set with it.
    table: Option<Buffer>,
    /// Each table corner's UV, as the vertex path has it.
    uvs: Option<Buffer>,
    tables: Option<Buffer>,
    /// Set 1, once all three are there.
    pub set: Option<DescriptorSet>,
    /// Set 4 per (quad block, order block), by raw handle.
    pairs: Vec<((Buffer, Buffer), DescriptorSet)>,
}

impl Compact {
    pub(crate) fn new(
        device: &majestix_vk::Device,
        (tables_layout, meshes_layout): (DescriptorSetLayout, DescriptorSetLayout),
    ) -> Self {
        Self {
            device: device.clone(),
            tables_layout,
            meshes_layout,
            table: None,
            uvs: None,
            tables: None,
            set: None,
            pairs: Vec::new(),
        }
    }

    /// The quad table `table` of `corners`: their exact UVs go up beside it.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn set_table(
        &mut self,
        queue: &majestix_vk::Queue,
        table: Buffer,
        corners: &[WorldVertex],
    ) -> anyhow::Result<()> {
        let mut uvs: Vec<[f32; 2]> = corners.iter().map(|v| v.uv).collect();
        if uvs.is_empty() {
            uvs.push([0.0; 2]);
        }
        let buffer = self.upload(queue, &uvs)?;
        self.table = Some(table);
        if let Some(old) = self.uvs.replace(buffer) {
            self.device.retire(old);
        }
        self.rebuild_set()
    }

    /// The water sprites of the atlas.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn set_sprites(
        &mut self,
        queue: &majestix_vk::Queue,
        sprites: &FluidSprites,
    ) -> anyhow::Result<()> {
        let buffer = self.upload(queue, std::slice::from_ref(&Tables::new(sprites)))?;
        if let Some(old) = self.tables.replace(buffer) {
            self.device.retire(old);
        }
        self.rebuild_set()
    }

    fn upload<T: numerobis::elem::Pod>(
        &self,
        queue: &majestix_vk::Queue,
        data: &[T],
    ) -> anyhow::Result<Buffer> {
        let desc = BufferDesc {
            priority: Priority::High,
            ..BufferDesc::new(
                std::mem::size_of_val(data) as u64,
                vk::BufferUsageFlags::STORAGE_BUFFER,
                MemoryUse::Device,
            )
        };
        Ok(self.device.create_buffer_init(queue, &desc, data)?)
    }

    fn rebuild_set(&mut self) -> anyhow::Result<()> {
        let (Some(table), Some(uvs), Some(tables)) = (self.table, self.uvs, self.tables) else {
            return Ok(());
        };
        let writes = [table, uvs, tables].map(Descriptor::buffer);
        let writes: Vec<Write> = (0..).zip(writes).map(|(b, d)| Write::new(b, d)).collect();
        let set = self
            .device
            .create_descriptor_set(self.tables_layout, &writes)?;
        if let Some(old) = self.set.replace(set) {
            self.device.retire(old);
        }
        Ok(())
    }

    /// Makes the set of each pair that has none (drops the stale ones:
    /// a set goes with its buffers).
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn sync_pairs(
        &mut self,
        pairs: impl Iterator<Item = (Buffer, Buffer)>,
    ) -> anyhow::Result<()> {
        let device = &self.device;
        self.pairs.retain(|(_, set)| device.is_live(set));
        for (quads, order) in pairs {
            let key = (quads, order);
            if self.pairs.iter().any(|&(k, _)| k == key) {
                continue;
            }
            let writes = [
                Write::new(0, Descriptor::buffer(quads)),
                Write::new(1, Descriptor::buffer(order)),
            ];
            let set = device.create_descriptor_set(self.meshes_layout, &writes)?;
            self.pairs.push((key, set));
        }
        Ok(())
    }

    /// The set binding `quads` and `order`, made by [`Self::sync_pairs`].
    pub(crate) fn pair(&self, quads: Buffer, order: Buffer) -> Option<DescriptorSet> {
        self.pairs
            .iter()
            .find(|&&(k, _)| k == (quads, order))
            .map(|&(_, set)| set)
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Whether translucent terrain goes up as compact quads
    /// ([`Self::upload_translucent`]); the meshes are made for it.
    pub fn compact_translucent(&self) -> bool {
        self.memory.compact.is_some() && self.pipelines.translucent_compact.is_some()
    }

    /// The atlas rectangles of the water textures, which compact water quads show.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn set_fluid_sprites(&mut self, sprites: &FluidSprites) -> anyhow::Result<()> {
        match &mut self.memory.compact {
            Some(compact) => compact.set_sprites(&self.layer.queue, sprites),
            None => Ok(()),
        }
    }

    /// Uploads a section's compact translucent quads.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn upload_translucent(
        &mut self,
        quads: &[TranslucentQuad],
    ) -> anyhow::Result<crate::TranslucentId> {
        Ok(crate::TranslucentId(
            self.memory.translucent_quads.upload(quads)?,
        ))
    }

    /// Frees quads from [`Self::upload_translucent`].
    pub fn free_translucent(&mut self, quads: crate::TranslucentId) {
        self.memory.translucent_quads.free(quads.0);
    }
}
