//! The frame kept while a shader pack loads: the next frame's world
//! copied out of its image once, then laid over the frames that follow
//! in the world's place (which isn't drawn), the UI on top.

use majestix_core::backend::{Barrier, Recording as RecordingOf};
use majestix_core::desc::{Access, Extent, Region, TextureDesc, TextureUsage};
use std::cell::Cell;

use ash::vk;
use majestix_vk::{DescriptorSet, InPass, Recording};

use crate::Renderer;
use crate::SwapchainFlag;

/// The kept frame.
pub(crate) struct Frozen {
    image: crate::texture::Texture,
    /// Copied: frames show it now.
    held: Cell<bool>,
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Keeps the next frame's world and shows it in its place until
    /// [`Self::thaw`]; `false` when the frame's image can't be copied.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn freeze(&mut self) -> anyhow::Result<bool> {
        if self.freeze.is_some() {
            return Ok(true);
        }
        let extent = self.swapchain.extent;
        if !self.swapchain.flags.on(SwapchainFlag::CanCopy)
            || extent.width == 0
            || extent.height == 0
        {
            return Ok(false);
        }
        let device = &self.layer.device;
        let format = majestix_vk::format::to_desc(self.swapchain.format)
            .ok_or_else(|| anyhow::anyhow!("no neutral name for {:?}", self.swapchain.format))?;
        let texture = device.create_texture(&TextureDesc::d2(
            format,
            extent.width,
            extent.height,
            TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?;
        let sampler = self.memory.textures.linear_sampler;
        let image = crate::texture::Texture::new(device, texture, sampler, 1)
            .inspect_err(|_| device.retire_texture(texture))?;
        self.freeze = Some(Frozen {
            image,
            held: Cell::new(false),
        });
        Ok(true)
    }

    /// The world is drawn again.
    pub fn thaw(&mut self) {
        if let Some(frozen) = self.freeze.take() {
            frozen.image.retire(&self.layer.device);
        }
    }

    /// The kept frame's set, once it is copied.
    pub(crate) fn frozen(&self) -> Option<DescriptorSet> {
        self.freeze.as_ref().filter(|f| f.held.get()).map(|f| f.image.set)
    }

    /// Whether this frame's world is to be kept.
    pub(crate) fn freezing(&self) -> bool {
        self.freeze.as_ref().is_some_and(|f| !f.held.get())
    }

    /// Copies `main` (a colour target, the world drawn) into the kept frame.
    pub(crate) fn record_freeze(&self, rec: &mut Recording<'_>, main: majestix_vk::Texture) {
        let Some(frozen) = self.freeze.as_ref() else {
            return;
        };
        let kept = frozen.image.texture;
        RecordingOf::barrier(
            rec,
            &[
                Barrier::texture(main, Access::COLOR_WRITE, Access::COPY_READ),
                Barrier::texture(kept, Access::NONE, Access::COPY_WRITE),
            ],
        );
        let (a, b) = (main.extent(), kept.extent());
        let whole = Region::whole(Extent::new(a.width.min(b.width), a.height.min(b.height)));
        rec.copy_texture(main, whole, kept, whole);
        RecordingOf::barrier(
            rec,
            &[
                Barrier::texture(main, Access::COPY_READ, Access::COLOR_WRITE),
                Barrier::texture(kept, Access::COPY_WRITE, Access::SAMPLED_READ),
            ],
        );
        frozen.held.set(true);
    }

    /// Lays the image of `set` over the whole pass; `flip` turns it
    /// upside down (a pack's, which lies as GL's do).
    pub(crate) fn draw_image(&self, ip: &mut InPass<'_, '_>, set: DescriptorSet, flip: bool) {
        let compose = &self.pipelines.compose;
        ip.bind_pipeline(compose.pipeline);
        ip.bind_descriptor_sets(
            vk::PipelineBindPoint::GRAPHICS,
            compose.layout,
            0,
            &[set],
            &[],
        );
        ip.push_constants(
            compose.layout,
            crate::pipeline::PUSH_STAGES,
            0,
            &[if flip { 1.0f32 } else { 0.0 }],
        );
        ip.draw(3, 1, 0, 0);
        self.recording.forget_all();
    }
}
