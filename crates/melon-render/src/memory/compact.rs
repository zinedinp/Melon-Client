//! The translucent terrain as compact quads ([`TranslucentQuad`], 32 bytes
//! a quad and a `u16` of order, where the vertex path keeps 112 and 12):
//! what `shaders/translucent.vert` reads beside them. Set 1 holds the quad
//! table, each corner's exact UV and the water sprites; set 4 a block of
//! quads with a block of order lists, one set per pair the draws use.
//! On with the terrain's multi-draws, unless `MELON_NO_COMPACT_WATER=1`.

use majestix_core::backend::{Arena, Backend, Device, Resource, Staging};
use majestix_core::desc::{BindingKind, BufferUsage, LayoutEntry, Memory, Priority};
use melon_world::fluid::FluidSprites;
use melon_world::mesh::WorldVertex;
use melon_world::translucent_quad::TranslucentQuad;
use numerobis::elem::Pod;

use crate::Renderer;
use crate::memory::mesh_arena::Uploads;
use miraculix::cast::Cast;

/// Whether the compact quads are wanted: unless `MELON_NO_COMPACT_WATER=1`.
pub(crate) fn wanted() -> bool {
    std::env::var_os("MELON_NO_COMPACT_WATER").is_none_or(|v| v != "1")
}

/// A storage buffer at `binding`.
const fn storage(binding: u32) -> LayoutEntry {
    LayoutEntry {
        binding,
        kind: BindingKind::Storage,
    }
}

/// Set 1: the quad table, the UVs, the tables.
pub(crate) const TABLES_LAYOUT: [LayoutEntry; 3] = [storage(0), storage(1), storage(2)];
/// Set 4: a block of quads and a block of order lists.
pub(crate) const MESHES_LAYOUT: [LayoutEntry; 2] = [storage(0), storage(1)];

/// Set 1's layout and set 4's, as the sets are made with, for the
/// pipelines made by hand: the device keeps them.
///
/// # Errors
///
/// Out of memory.
pub(crate) fn create_layouts(
    device: &majestix_vk::Device,
) -> anyhow::Result<(
    majestix_vk::DescriptorSetLayout,
    majestix_vk::DescriptorSetLayout,
)> {
    Ok((
        device.set_layout(&TABLES_LAYOUT)?,
        device.set_layout(&MESHES_LAYOUT)?,
    ))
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

/// A storage buffer filled once by the next frame's copies.
fn filled<T: Pod, B: Backend>(device: &B::Device, data: &[T]) -> anyhow::Result<B::Arena<T>> {
    let mut arena = device.create_arena::<T>(
        data.len().wrapping_as::<u32>(),
        BufferUsage::STORAGE,
        Memory::Device,
        Priority::High,
    )?;
    arena.alloc(data).expect("a new arena fits its data");
    Ok(arena)
}

/// A storage binding of all of `buffer`.
fn whole<B: Backend>(buffer: B::Buffer) -> Resource<B> {
    Resource::Storage {
        buffer,
        offset: 0,
        size: majestix_core::backend::Buffer::size(&buffer),
    }
}

/// A block of quads and a block of order lists.
type Pair<B> = (<B as Backend>::Buffer, <B as Backend>::Buffer);

/// What the compact quads' draws bind besides the arena.
pub(crate) struct Compact<B: Backend = majestix_vk::Vulkan> {
    device: B::Device,
    staging: B::Staging,
    /// The quad table's buffer, set with it.
    table: Option<B::Buffer>,
    /// Each table corner's UV, as the vertex path has it.
    uvs: Option<B::Arena<[f32; 2]>>,
    tables: Option<B::Arena<Tables>>,
    /// Set 1, once all three are there.
    pub set: Option<B::BindSet>,
    /// Set 4 per (quad block, order block).
    pairs: Vec<(Pair<B>, B::BindSet)>,
}

impl<B: Backend> Compact<B> {
    pub(crate) fn new(device: &B::Device, frames: &B::Frames) -> Self {
        Self {
            device: device.clone(),
            staging: device.create_staging(frames, 0, 64 * 1024),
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
        device: &B::Device,
        table: B::Buffer,
        corners: &[WorldVertex],
    ) -> anyhow::Result<()> {
        let mut uvs: Vec<[f32; 2]> = corners.iter().map(|v| v.uv).collect();
        if uvs.is_empty() {
            uvs.push([0.0; 2]);
        }
        self.uvs = Some(filled::<_, B>(device, &uvs)?);
        self.table = Some(table);
        self.rebuild_set()
    }

    /// The water sprites of the atlas.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn set_sprites(&mut self, sprites: &FluidSprites) -> anyhow::Result<()> {
        self.tables = Some(filled::<_, B>(
            &self.device,
            std::slice::from_ref(&Tables::new(sprites)),
        )?);
        self.rebuild_set()
    }

    fn rebuild_set(&mut self) -> anyhow::Result<()> {
        let (Some(table), Some(uvs), Some(tables)) = (self.table, &self.uvs, &self.tables) else {
            return Ok(());
        };
        let resources = [
            (0, whole::<B>(table)),
            (1, whole::<B>(uvs.buffer())),
            (2, whole::<B>(tables.buffer())),
        ];
        let set = self.device.create_bind_set(&TABLES_LAYOUT, &resources)?;
        // The old set went with a replaced buffer, or goes now.
        if let Some(old) = self.set.replace(set)
            && self.device.is_live_set(&old)
        {
            self.device.retire_bind_set(old);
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
        pairs: impl Iterator<Item = Pair<B>>,
    ) -> anyhow::Result<()> {
        let device = &self.device;
        self.pairs.retain(|(_, set)| device.is_live_set(set));
        for (quads, order) in pairs {
            let key = (quads, order);
            if self.pairs.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let set = device.create_bind_set(
                &MESHES_LAYOUT,
                &[(0, whole::<B>(quads)), (1, whole::<B>(order))],
            )?;
            self.pairs.push((key, set));
        }
        Ok(())
    }

    /// The set binding `quads` and `order`, made by [`Self::sync_pairs`].
    pub(crate) fn pair(&self, quads: B::Buffer, order: B::Buffer) -> Option<&B::BindSet> {
        self.pairs
            .iter()
            .find(|(k, _)| *k == (quads, order))
            .map(|(_, set)| set)
    }

    /// Bytes the queued copies take.
    fn pending_bytes(&self) -> usize {
        self.uvs.as_ref().map_or(0, Arena::pending_bytes)
            + self.tables.as_ref().map_or(0, Arena::pending_bytes)
    }
}

impl<B: Backend> Uploads<B> for Compact<B> {
    fn has_copies(&self) -> bool {
        self.pending_bytes() > 0
    }

    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        Ok(self.staging.prepare(frame, self.pending_bytes())?)
    }

    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool {
        let mut recorded = false;
        if let Some(uvs) = &mut self.uvs {
            recorded |= uvs.record(frame, rec, &mut self.staging);
        }
        if let Some(tables) = &mut self.tables {
            recorded |= tables.record(frame, rec, &mut self.staging);
        }
        recorded
    }

    fn submitted(&mut self) {
        if let Some(uvs) = &mut self.uvs {
            uvs.submitted();
        }
        if let Some(tables) = &mut self.tables {
            tables.submitted();
        }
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
            Some(compact) => compact.set_sprites(sprites),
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
