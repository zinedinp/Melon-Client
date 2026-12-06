//! Giving GPU memory back when it runs short (another program took VRAM,
//! or an allocation failed: [`pressure`]), and what is sized with the
//! window while it stays minimized. Everything let go is made again when
//! a frame needs it.

use std::time::{Duration, Instant};

use majestix_core::backend::Device as _;
use melon_base::gfx::pressure;

use crate::Renderer;

/// The least time between two trims, while memory stays short.
const COOLDOWN: Duration = Duration::from_secs(2);
/// Frames in a row without an image (2 s at the minimized frame cap)
/// before the window's targets go.
const HIDDEN_FRAMES: u32 = 20;

impl<P: crate::Platform> Renderer<P> {
    /// Before a frame: trims when memory ran short, and lets the window's
    /// targets go once it stayed minimized.
    pub(crate) fn trim_if_short(&mut self) {
        if self.frames.hidden == HIDDEN_FRAMES && !self.swapchain.images.is_empty() {
            melon_base::info!("renderer: minimized, the window's targets go until it shows again");
            // The next image acquired makes them anew.
            self.destroy_swapchain_resources();
            self.trim_memory();
            return;
        }
        let cooled = self
            .frames
            .trimmed
            .is_none_or(|at| at.elapsed() >= COOLDOWN);
        if cooled && pressure::take() {
            self.trim_memory();
        }
    }

    /// Lets go of what is only kept to save work: the spare mesh blocks,
    /// the staging buffers and the blur's targets.
    pub fn trim_memory(&mut self) {
        self.frames.trimmed = Some(Instant::now());
        let Some(ring) = self.ring.as_ref() else {
            return;
        };
        let memory = &mut self.memory;
        let before = mesh_block_bytes(memory);
        memory.meshes.trim(ring);
        memory.quad_meshes.trim(ring);
        memory.particle_meshes.trim(ring);
        memory.line_meshes.trim(ring);
        memory.index_lists.trim(ring);
        memory.translucent_quads.trim(ring);
        // The old one retires as it drops; as `setup` makes it.
        memory.textures.update_staging = self.device.create_staging(ring, 1 << 20, 64 * 1024);
        self.blur.destroy_targets();
        let freed = before.saturating_sub(mesh_block_bytes(&self.memory));
        let vram = P::vram(&self.device).map_or_else(String::new, |(used, budget)| {
            format!("; VRAM {} of {} MiB in use", used >> 20, budget >> 20)
        });
        melon_base::info!(
            "renderer: GPU memory trimmed, {} MiB of spare mesh blocks and the staging buffers{vram}",
            freed >> 20
        );
    }
}

/// Bytes of every mesh arena's blocks.
fn mesh_block_bytes<B: majestix_core::backend::Backend>(memory: &super::Memory<B>) -> u64 {
    [
        memory.meshes.usage().0,
        memory.quad_meshes.usage().0,
        memory.particle_meshes.usage().0,
        memory.line_meshes.usage().0,
        memory.index_lists.usage().0,
        memory.translucent_quads.usage().0,
    ]
    .iter()
    .sum()
}
