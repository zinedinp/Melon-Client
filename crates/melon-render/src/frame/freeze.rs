//! The frame kept while a shader pack loads: the next frame's world
//! copied out of its image once, then laid over the frames that follow
//! in the world's place (which isn't drawn), the UI on top.

use std::cell::Cell;

use ash::vk;
use majestix_vk::{
    Barriers, Descriptor, DescriptorSet, Image, ImageBarrier, ImageDesc, ImageView, InPass,
    Recording, Scope, ViewDesc, Write,
};

use crate::Renderer;
use crate::SwapchainFlag;
use crate::post::gpu::COLOR_LAYER;

/// The kept frame.
pub(crate) struct Frozen {
    image: Image,
    view: ImageView,
    set: DescriptorSet,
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
        let image = device.create_image(&ImageDesc::d2(
            self.swapchain.format,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
        ))?;
        let made = device
            .create_image_view(&ViewDesc::d2(image))
            .and_then(|view| {
                device
                    .create_descriptor_set(
                        self.pipelines.layout,
                        &[Write::new(
                            0,
                            Descriptor::sampled(view, self.memory.textures.linear_sampler),
                        )],
                    )
                    .map(|set| (view, set))
                    .inspect_err(|_| {
                        device.retire(view);
                    })
            });
        match made {
            Ok((view, set)) => {
                self.freeze = Some(Frozen {
                    image,
                    view,
                    set,
                    held: Cell::new(false),
                });
                Ok(true)
            }
            Err(e) => {
                device.retire(image);
                Err(e.into())
            }
        }
    }

    /// The world is drawn again.
    pub fn thaw(&mut self) {
        if let Some(frozen) = self.freeze.take() {
            let device = &self.layer.device;
            device.retire(frozen.set);
            device.retire(frozen.view);
            device.retire(frozen.image);
        }
    }

    /// The kept frame's set, once it is copied.
    pub(crate) fn frozen(&self) -> Option<DescriptorSet> {
        self.freeze.as_ref().filter(|f| f.held.get()).map(|f| f.set)
    }

    /// Whether this frame's world is to be kept.
    pub(crate) fn freezing(&self) -> bool {
        self.freeze.as_ref().is_some_and(|f| !f.held.get())
    }

    /// Copies `main` (resting where the frame's colour does, the world
    /// drawn) into the kept frame.
    pub(crate) fn record_freeze(&self, rec: &mut Recording<'_>, main: Image) {
        let Some(frozen) = self.freeze.as_ref() else {
            return;
        };
        let rest = self.swapchain.rest;
        let drawn = Scope::new(
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        );
        let read = Scope::new(
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_READ,
        );
        let written = Scope::new(
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        let (src, dst) = (
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        rec.barrier(&Barriers {
            images: &[
                ImageBarrier::whole(main, drawn, read, rest, src),
                ImageBarrier::whole(
                    frozen.image,
                    Scope::new(vk::PipelineStageFlags2::COPY, vk::AccessFlags2::NONE),
                    written,
                    vk::ImageLayout::UNDEFINED,
                    dst,
                ),
            ],
            ..Barriers::default()
        });
        let (a, b) = (main.extent(), frozen.image.extent());
        rec.copy_image(
            main,
            src,
            frozen.image,
            dst,
            &[vk::ImageCopy {
                src_subresource: COLOR_LAYER,
                src_offset: vk::Offset3D::default(),
                dst_subresource: COLOR_LAYER,
                dst_offset: vk::Offset3D::default(),
                extent: vk::Extent3D {
                    width: a.width.min(b.width),
                    height: a.height.min(b.height),
                    depth: 1,
                },
            }],
        );
        let attachment = Scope::new(
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_READ | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        );
        rec.barrier(&Barriers {
            images: &[
                ImageBarrier::whole(main, read, attachment, src, rest),
                ImageBarrier::whole(
                    frozen.image,
                    written,
                    Scope::new(
                        vk::PipelineStageFlags2::FRAGMENT_SHADER,
                        vk::AccessFlags2::SHADER_SAMPLED_READ,
                    ),
                    dst,
                    vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                ),
            ],
            ..Barriers::default()
        });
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
            vk::ShaderStageFlags::FRAGMENT,
            0,
            &[if flip { 1.0f32 } else { 0.0 }],
        );
        ip.draw(3, 1, 0, 0);
        self.recording.forget_all();
    }
}
