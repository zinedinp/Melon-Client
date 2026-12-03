//! What goes into buffers with the next frame's copies, and the barriers
//! the copies share.

use majestix_core::backend::{Arena, Backend, Barrier, Device, Recording, Staging};
use majestix_core::desc::{Access, BufferUsage, Memory, Priority};
use miraculix::cast::Cast;
use numerobis::elem::Pod;

/// What the frame does with everything that copies into buffers alike,
/// whatever its elements.
pub trait Uploads<B: Backend> {
    /// Whether copies are queued.
    fn has_copies(&self) -> bool;

    /// Room in this frame's staging buffer for the queued copies: done
    /// before the frame acquires an image, so running out of memory skips
    /// the frame instead of breaking it halfway.
    ///
    /// # Errors
    ///
    /// Out of memory.
    fn prepare(&mut self, frame: &B::Frame<'_>) -> anyhow::Result<()>;

    /// Records the queued copies; whether there were any.
    fn record(&mut self, frame: &B::Frame<'_>, rec: &mut B::Recording<'_>) -> bool;

    /// The frame [`Self::record`] recorded into was submitted: its copies
    /// are done with. Until then they stay queued, so a frame that fails
    /// after recording them doesn't leave meshes drawn that were never
    /// filled (whose garbage quads index past the quad table).
    fn submitted(&mut self);
}

/// Records every one's copies, between the barriers they share: after
/// what the last frames read, before what this one reads.
pub fn record_all<B: Backend>(
    frame: &B::Frame<'_>,
    rec: &mut B::Recording<'_>,
    uploads: &mut [Option<&mut dyn Uploads<B>>],
) {
    const DRAWN: Access = Access::VERTEX_READ
        .with(Access::INDEX_READ)
        .with(Access::STORAGE_READ);
    if !uploads.iter().flatten().any(|a| a.has_copies()) {
        for upload in uploads.iter_mut().flatten() {
            upload.record(frame, rec);
        }
        return;
    }
    rec.barrier(&[Barrier::memory(DRAWN, Access::COPY_WRITE)]);
    let mut recorded = false;
    for upload in uploads.iter_mut().flatten() {
        recorded |= upload.record(frame, rec);
    }
    if recorded {
        rec.barrier(&[Barrier::memory(Access::COPY_WRITE, DRAWN)]);
    }
}

/// One buffer of `T`s, filled by the next frame's copies.
pub struct Filled<T: Pod, B: Backend> {
    staging: B::Staging,
    arena: B::Arena<T>,
}

impl<T: Pod, B: Backend> Filled<T, B> {
    /// A buffer of `data`, usable as `usage`.
    ///
    /// # Errors
    ///
    /// Out of memory.
    ///
    /// # Panics
    ///
    /// Never: a new arena fits its data.
    pub fn new(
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

    #[must_use]
    pub fn buffer(&self) -> B::Buffer {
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
