//! The frame kept while a shader pack loads: the next frame's world
//! copied out of its image once, then laid over the frames that follow
//! in the world's place (which isn't drawn), the UI on top.

use majestix_core::backend::{
    Barrier, Commands as _, Device as _, InPass as _, Recording as RecordingOf, Texture as _,
};
use majestix_core::desc::{Access, Extent, Region, TextureDesc, TextureUsage};
use std::cell::Cell;

use crate::Renderer;
use crate::SwapchainFlag;

/// The kept frame.
pub(crate) struct Frozen<B: majestix_core::backend::Backend> {
    image: melon_base::gfx::texture::Texture<B>,
    /// Copied: frames show it now.
    held: Cell<bool>,
}

impl<P: crate::Platform> Renderer<P> {
    /// The world is drawn again.
    pub fn thaw(&mut self) {
        if let Some(frozen) = self.freeze.take() {
            frozen.image.retire(&self.device);
        }
    }
}

impl<P: crate::Platform> Renderer<P> {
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
        // The world's image is what is kept, at its own size.
        let (extent, _) = self.scene_sized();
        if !self.swapchain.flags.on(SwapchainFlag::CanCopy)
            || extent.width == 0
            || extent.height == 0
        {
            return Ok(false);
        }
        let device = &self.device;
        let texture = device.create_texture(&TextureDesc::d2(
            self.swapchain.format,
            extent.width,
            extent.height,
            TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?;
        let sampler = self.memory.textures.linear_sampler;
        let image = melon_base::gfx::texture::Texture::new(&**device, texture, sampler, 1)
            .inspect_err(|_| device.retire_texture(texture))?;
        self.freeze = Some(Frozen {
            image,
            held: Cell::new(false),
        });
        Ok(true)
    }

    /// The kept frame's set, once it is copied.
    pub(crate) fn frozen(&self) -> Option<crate::SetOf<P>> {
        self.freeze
            .as_ref()
            .filter(|f| f.held.get())
            .map(|f| f.image.set.clone())
    }

    /// Whether this frame's world is to be kept.
    pub(crate) fn freezing(&self) -> bool {
        self.freeze.as_ref().is_some_and(|f| !f.held.get())
    }

    /// Copies `main` (a colour target, the world drawn) into the kept frame.
    pub(crate) fn record_freeze(&self, rec: &mut crate::RecOf<'_, P>, main: crate::TexOf<P>) {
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
    pub(crate) fn draw_image(
        &self,
        ip: &mut crate::PassOf<'_, '_, P>,
        set: &crate::SetOf<P>,
        flip: bool,
    ) {
        ip.bind_pipeline(self.pipelines.compose);
        ip.bind_set(0, set, &[]);
        ip.push(0, &[if flip { 1.0f32 } else { 0.0 }]);
        ip.draw(3, 1, 0, 0);
        self.recording.forget_all();
    }
}
