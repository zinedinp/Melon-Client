//! Every baked block quad's four corners, in one storage buffer the terrain shader reads.

use majestix_core::backend::{Arena, Backend, Device, Features, Resource, Staging};
use majestix_core::desc::{BindingKind, BufferUsage, Format, LayoutEntry, Memory, Priority};
use melon_base::gfx::uploads::Uploads;
use melon_world::mesh::WorldVertex;

use crate::{QuadCorner, Renderer};
use miraculix::cast::Cast;

/// The set of the table and of each mesh buffer: one storage buffer.
pub(crate) const LAYOUT: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::Storage,
}];

/// The same on the GL floor: one buffer texture.
const TEXEL_LAYOUT: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::TexelBuffer,
}];

/// How the terrain shader reads the quads and the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pull {
    /// As storage buffers.
    Storage,
    /// As buffer textures of `R32Uint`: no storage buffer in a vertex
    /// shader (the GL floor).
    Texels,
}

impl Pull {
    /// What `device` reads in a vertex shader.
    pub(crate) fn of<B: Backend>(device: &B::Device) -> Self {
        if device.features().contains(Features::STORAGE_IN_VERTEX) {
            Self::Storage
        } else {
            Self::Texels
        }
    }

    /// The set layout of the table and of each mesh buffer.
    pub(crate) const fn layout(self) -> &'static [LayoutEntry] {
        match self {
            Self::Storage => &LAYOUT,
            Self::Texels => &TEXEL_LAYOUT,
        }
    }

    /// The gathered draws' offsets (set 2, `cull::indirect`).
    pub(crate) const fn draws_layout(self) -> &'static [LayoutEntry] {
        match self {
            Self::Storage => &crate::cull::indirect::LAYOUT,
            Self::Texels => &TEXEL_LAYOUT,
        }
    }

    /// How a buffer the terrain shader reads is bound.
    pub(crate) const fn usage(self) -> BufferUsage {
        match self {
            Self::Storage => BufferUsage::STORAGE,
            Self::Texels => BufferUsage::TEXEL,
        }
    }

    /// A set binding all of `buffer`, and the view it binds through: as
    /// `R32Uint` texels on the floor.
    fn bind<B: Backend>(
        self,
        device: &B::Device,
        buffer: B::Buffer,
        size: u64,
    ) -> anyhow::Result<(B::BindSet, Option<B::TexelView>)> {
        self.bind_as::<B>(device, (buffer, size), Format::R32Uint)
    }

    /// [`Self::bind`], the texels of `format` on the floor.
    pub(crate) fn bind_as<B: Backend>(
        self,
        device: &B::Device,
        (buffer, size): (B::Buffer, u64),
        format: Format,
    ) -> anyhow::Result<(B::BindSet, Option<B::TexelView>)> {
        Ok(match self {
            Self::Storage => {
                let resource = Resource::Storage {
                    buffer,
                    offset: 0,
                    size,
                };
                (device.create_bind_set(&LAYOUT, &[(0, resource)])?, None)
            }
            Self::Texels => {
                let view = device.create_texel_view(buffer, format)?;
                match device.create_bind_set(&TEXEL_LAYOUT, &[(0, Resource::Texels(view))]) {
                    Ok(set) => (set, Some(view)),
                    Err(e) => {
                        device.retire_texel_view(view);
                        return Err(e.into());
                    }
                }
            }
        })
    }
}

/// The table (set 1 of the terrain pipelines), filled by the next frame's
/// copies; a replaced one retires, frames in flight still read it.
pub(crate) struct QuadTable<B: Backend> {
    device: B::Device,
    pull: Pull,
    staging: B::Staging,
    /// None before a world's.
    current: Option<Table<B>>,
}

/// The corners, the set binding them and the view it binds through.
struct Table<B: Backend> {
    arena: B::Arena<QuadCorner>,
    set: B::BindSet,
    view: Option<B::TexelView>,
}

impl<B: Backend> QuadTable<B> {
    pub(crate) fn new(device: &B::Device, frames: &B::Frames) -> Self {
        Self {
            device: device.clone(),
            pull: Pull::of::<B>(device),
            staging: device.create_staging(frames, 0, 64 * 1024),
            current: None,
        }
    }

    /// The set binding the table, once there is one.
    pub(crate) fn set(&self) -> Option<&B::BindSet> {
        self.current.as_ref().map(|t| &t.set)
    }

    /// Replaces the table with `corners`; returns its buffer.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn replace(&mut self, corners: &[QuadCorner]) -> anyhow::Result<B::Buffer> {
        let device = &self.device;
        // Every terrain draw reads it.
        let mut arena = device.create_arena::<QuadCorner>(
            corners.len().wrapping_as::<u32>(),
            self.pull.usage(),
            Memory::Device,
            Priority::High,
        )?;
        arena.alloc(corners).expect("a new arena fits its corners");
        let buffer = arena.buffer();
        let (set, view) =
            self.pull
                .bind::<B>(device, buffer, std::mem::size_of_val(corners) as u64)?;
        // The old arena retires its buffer, and its set with it; a view
        // goes by hand.
        let new = Table { arena, set, view };
        if let Some(Table {
            set: old_set,
            view: Some(old_view),
            ..
        }) = self.current.replace(new)
        {
            device.retire_bind_set(old_set);
            device.retire_texel_view(old_view);
        }
        Ok(buffer)
    }
}

impl<B: Backend> Uploads<B> for QuadTable<B> {
    fn has_copies(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|t| t.arena.pending_bytes() > 0)
    }

    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        let bytes = self.current.as_ref().map_or(0, |t| t.arena.pending_bytes());
        Ok(self.staging.prepare(frame, bytes)?)
    }

    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool {
        self.current
            .as_mut()
            .is_some_and(|t| t.arena.record(frame, rec, &mut self.staging))
    }

    fn submitted(&mut self) {
        if let Some(t) = &mut self.current {
            t.arena.submitted();
        }
    }
}

impl<P: crate::Platform> Renderer<P> {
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
        let buffer = self.memory.quad_table.replace(&corners)?;
        if let Some(compact) = &mut self.memory.compact {
            compact.set_table(&self.device, buffer, vertices)?;
        }
        Ok(())
    }
}

/// The arena whose blocks a [`QuadSets`] entry binds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    /// The terrain's quads.
    Quads,
    /// The vertex meshes, which a shader pack's model prelude reads.
    Vertices,
}

/// One mesh buffer's set.
struct QuadSet<B: Backend> {
    buffer: B::Buffer,
    set: B::BindSet,
    /// The buffer texture it binds through ([`Pull::Texels`]).
    view: Option<B::TexelView>,
    owner: Owner,
}

/// A set per terrain mesh buffer, binding it as storage (set 4). A set
/// goes stale with its buffer, which retires once no frame draws from it;
/// a buffer texture's set, once its arena no longer has the buffer.
pub(crate) struct QuadSets<B: Backend> {
    device: B::Device,
    pull: Pull,
    sets: Vec<QuadSet<B>>,
}

impl<B: Backend> QuadSets<B> {
    pub(crate) fn new(device: &B::Device) -> Self {
        Self {
            device: device.clone(),
            pull: Pull::of::<B>(device),
            sets: Vec::new(),
        }
    }

    /// Makes a set for each of `owner`'s `buffers` that has none yet, and
    /// drops the sets that went stale with their buffer.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn sync(
        &mut self,
        owner: Owner,
        buffers: impl Iterator<Item = B::Buffer> + Clone,
    ) -> anyhow::Result<()> {
        let device = &self.device;
        if self.pull == Pull::Storage {
            self.sets.retain(|s| device.is_live_set(&s.set));
        } else {
            // A view keeps its set live: what the arena no longer has goes.
            let mut kept = Vec::with_capacity(self.sets.len());
            for s in self.sets.drain(..) {
                if s.owner != owner || buffers.clone().any(|b| b == s.buffer) {
                    kept.push(s);
                } else {
                    device.retire_bind_set(s.set);
                    if let Some(view) = s.view {
                        device.retire_texel_view(view);
                    }
                }
            }
            self.sets = kept;
        }
        for buffer in buffers {
            if self.get(buffer).is_some() {
                continue;
            }
            let size = majestix_core::backend::Buffer::size(&buffer);
            let (set, view) = self.pull.bind::<B>(&self.device, buffer, size)?;
            self.sets.push(QuadSet {
                buffer,
                set,
                view,
                owner,
            });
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
            .find(|s| s.buffer == buffer)
            .map(|s| &s.set)
    }
}
