//! The UI's vertices: a mapped ring with a range per frame slot, and the
//! quads' shared indices.

use majestix_core::backend::{Backend, Device, Frames, Mapped, Slot};
use majestix_core::desc::BufferUsage;
use miraculix::cast::Cast;

use crate::gfx::quad::Vertex;
use crate::gfx::uploads::{Filled, Uploads};

/// Vertices a frame's UI holds at most.
pub const VERTEX_CAPACITY: usize = 1 << 16;

pub struct UiVertices<B: Backend> {
    ring: B::Mapped<Vertex>,
    /// Where each slot's range starts in the ring's buffer.
    offsets: Vec<u64>,
    /// Six indices per quad, shared by every frame: vanilla's `QUADS`
    /// pattern (0, 1, 2, 2, 3, 0).
    indices: Filled<u32, B>,
}

/// What a frame binds: its slot's vertices, and the indices.
pub struct Bound<B: Backend> {
    pub vertices: B::Buffer,
    pub offset: u64,
    pub indices: B::Buffer,
}

impl<B: Backend> UiVertices<B> {
    /// A range of [`VERTEX_CAPACITY`] vertices per slot of `frames`, and the
    /// indices, which the next frame copies in ([`Uploads`]).
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn new(device: &B::Device, frames: &B::Frames) -> anyhow::Result<Self> {
        let pattern: Vec<u32> = (0..(VERTEX_CAPACITY / 4).wrapping_as::<u32>())
            .flat_map(|quad| [0, 1, 2, 2, 3, 0].map(|corner| quad * 4 + corner))
            .collect();
        let indices = Filled::new(device, frames, &pattern, BufferUsage::INDEX)?;
        let ring = device.create_mapped::<Vertex>(frames, VERTEX_CAPACITY, BufferUsage::VERTEX)?;
        let count = frames.count();
        let offsets = (0..count)
            .map(|index| ring.offset(Slot { index, count }))
            .collect();
        Ok(Self {
            ring,
            offsets,
            indices,
        })
    }

    /// Frame slot `slot`'s vertices and the indices.
    #[must_use]
    pub fn bound(&self, slot: usize) -> Bound<B> {
        Bound {
            vertices: self.ring.buffer(),
            offset: self.offsets[slot],
            indices: self.indices.buffer(),
        }
    }

    /// Writes the frame's vertices, at most [`VERTEX_CAPACITY`] of them.
    pub fn write(&mut self, frame: &B::Frame<'_>, vertices: &[Vertex]) {
        let vertices = &vertices[..vertices.len().min(VERTEX_CAPACITY)];
        self.ring.write(frame)[..vertices.len()].copy_from_slice(vertices);
    }
}

impl<B: Backend> Uploads<B> for UiVertices<B> {
    fn has_copies(&self) -> bool {
        self.indices.has_copies()
    }

    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()> {
        self.indices.prepare(frame)
    }

    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool {
        self.indices.record(frame, rec)
    }

    fn submitted(&mut self) {
        self.indices.submitted();
    }
}
