//! The menu background blur (`Screen.extractBlurredBackground`). The
//! frame is copied (or shrunk) into an image of its own and blurred along
//! x into a second through majestix-vk; the y axis is drawn into the
//! swapchain in the frame's own render pass.

use majestix_core::backend::{Barrier, Device as _, Recording as RecordingOf, Resource, View};
use majestix_core::desc::{
    Access, Extent, Filter, Load, PassDesc, Region, Store, TextureDesc, TextureUsage,
};
use majestix_vk::{RenderTarget, Texture};
use crate::SwapchainFlag;
use crate::{Frame, Renderer, pipeline};
use ash::vk;
use crate::pipeline::{Formats, formats};
use majestix_vk::{DescriptorSet, Sampler};
use melon_base::gfx::quad::DrawCall;
use miraculix::cast::Cast;

/// What blurring needs besides the swapchain.
pub(crate) struct Blur {
    /// majestix-vk's part; given up in [`Self::destroy`], before the device goes.
    own: Option<Own>,
    /// Built for the frame's own render pass, which draws the y axis.
    vertical: pipeline::Pass,
    /// The renderer's sampler [`Targets::vertical_set`] names.
    vertical_sampler: Sampler,
    /// Whether the frame is blurred at half size.
    halve: bool,
    targets: Option<Targets>,
}

/// The x axis's pass and what it draws with.
struct Own {
    device: majestix_vk::Device,
    horizontal: pipeline::Pass,
    sampler: Sampler,
}

struct Targets {
    /// The swapchain's size they were made for.
    extent: vk::Extent2D,
    /// Their own: half of it, or all of it without [`Blur::halve`].
    size: vk::Extent2D,
    /// The frame, shrunk or copied out of the swapchain image.
    copy: Texture,
    /// The frame blurred along x.
    scratch: Texture,
    /// Draws into `scratch`.
    target: RenderTarget,
    /// Samples `copy` for [`Blur::horizontal`].
    copy_set: DescriptorSet,
    /// Samples `scratch` for [`Blur::vertical`].
    vertical_set: DescriptorSet,
}

impl Targets {
    /// The frames in flight that sample them keep them until they are done.
    fn retire(self, device: &majestix_vk::Device) {
        device.retire_target(self.target);
        device.retire_bind_set(self.copy_set);
        device.retire_bind_set(self.vertical_set);
        device.retire_texture(self.copy);
        device.retire_texture(self.scratch);
    }
}

/// What the x axis does with `scratch`, all of which it draws.
const X_AXIS: (Load, Store) = (Load::DontCare, Store::Keep);

impl Blur {
    /// The physical device tells whether `format` can be blitted down to half size.
    pub(crate) fn new(
        layer: &majestix_vk::Device,
        format: vk::Format,
        frame: Formats,
        sampler: Sampler,
    ) -> anyhow::Result<Self> {
        let color = formats(format, None)?;
        let horizontal = pipeline::blur::create(layer, color)?;
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let vertical = pipeline::blur::create(layer, frame)?;
        let features = layer.format_properties(format).optimal_tiling_features;
        let halve = features.contains(
            vk::FormatFeatureFlags::BLIT_SRC
                | vk::FormatFeatureFlags::BLIT_DST
                | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
        );
        Ok(Self {
            own: Some(Own {
                device: layer.clone(),
                horizontal,
                sampler: layer.create_sampler(&sampler_info)?,
            }),
            vertical,
            vertical_sampler: sampler,
            halve,
            targets: None,
        })
    }

    pub(crate) fn destroy(&mut self) {
        self.destroy_targets();
        if let Some(own) = self.own.take() {
            self.vertical.retire(&own.device);
            own.horizontal.retire(&own.device);
            own.device.retire(own.sampler);
        }
    }

    /// Retires the images and what names them: the frames in flight that
    /// sample them keep them until they are done.
    pub(crate) fn destroy_targets(&mut self) {
        if let (Some(targets), Some(own)) = (self.targets.take(), &self.own) {
            targets.retire(&own.device);
        }
    }

    /// The images for `extent`, made if the last frame had none or another size.
    fn ensure_targets(&mut self, format: vk::Format, extent: vk::Extent2D) -> anyhow::Result<()> {
        if self.targets.as_ref().is_some_and(|t| t.extent == extent) {
            return Ok(());
        }
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the blur was destroyed"))?;
        let device = own.device.clone();
        self.destroy_targets();
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the blur was destroyed"))?;
        let size = if self.halve {
            vk::Extent2D {
                width: extent.width.div_ceil(2),
                height: extent.height.div_ceil(2),
            }
        } else {
            extent
        };
        let format = majestix_vk::format::to_desc(format)
            .ok_or_else(|| anyhow::anyhow!("no neutral name for {format:?}"))?;
        let image = |usage| {
            device.create_texture(&TextureDesc::d2(
                format,
                size.width,
                size.height,
                usage | TextureUsage::SAMPLED,
            ))
        };
        let copy = image(TextureUsage::COPY_DST)?;
        let scratch = image(TextureUsage::COLOR_TARGET)?;
        let target = device.create_target(&[View::whole(scratch)], None)?;
        let desc = PassDesc {
            colors: &[X_AXIS],
            depth: None,
        };
        device.prepare_pass(&target, &desc)?;
        let set = |texture, sampler| {
            device.create_bind_set(
                &melon_base::gfx::texture::LAYOUT,
                &[(0, Resource::Sampled { texture, sampler })],
            )
        };
        let copy_set = set(copy, own.sampler)?;
        let vertical_set = set(scratch, self.vertical_sampler)?;
        self.targets = Some(Targets {
            extent,
            size,
            copy,
            scratch,
            target,
            copy_set,
            vertical_set,
        });
        Ok(())
    }
}

pub(crate) const COLOR: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

impl<P: crate::OnVulkan> Renderer<P> {
    /// Whether this frame can be blurred.
    pub(crate) fn prepare_blur(&mut self) -> bool {
        if !self.swapchain.flags.on(SwapchainFlag::CanCopy) {
            return false;
        }
        let made = self
            .blur
            .ensure_targets(self.swapchain.format, self.swapchain.extent);
        if let Err(e) = &made {
            melon_base::warn!("Blur unavailable: {e:#}");
            self.swapchain.flags.set(SwapchainFlag::CanCopy, false);
        }
        made.is_ok()
    }

    /// Everything after the scene's pass: the swapchain's `image` blurred
    /// into itself, then the UI drawn over it.
    pub(crate) fn record_blur(
        &self,
        scene_pass: &mut crate::pass::scene::ScenePass<'_, '_>,
        image: Texture,
        radius: f32,
        frame: &Frame<'_>,
        late_calls: &[DrawCall],
    ) {
        let (Some(targets), Some(own)) = (&self.blur.targets, &self.blur.own) else {
            return;
        };
        let image_index = scene_pass.image_index;
        let rec = scene_pass.recording();
        self.gpu_timer.pass(rec, "blur");
        let extent = self.swapchain.extent;
        let size = targets.size;
        let halved = size != extent;
        copy_frame(rec, image, targets, extent);
        let radius = if halved {
            (radius / 2.0).floor()
        } else {
            radius
        };
        blur_x(rec, own, targets, radius);

        // The y axis, straight into the swapchain in the frame's own pass.
        let vertical = &self.blur.vertical;
        let push = [0.0, 1.0 / size.height.nearest_as::<f32>(), radius, 0.0];
        // The label opened outside the pass closes outside it.
        self.gpu_timer.close_pass(scene_pass.recording());
        let start = melon_base::gfx::vulkan::vk_util::PassStart::Overwrite;
        let target = self.scene_target(image_index);
        scene_pass.begin(start, crate::pass::scene::Into::Scene(target, [0.0; 4]));
        let ip = scene_pass.in_pass();
        ip.set_viewport(0, &[viewport(extent)]);
        ip.set_scissor(0, &[whole(extent)]);
        ip.bind_pipeline(vertical.pipeline);
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        ip.bind_descriptor_sets(graphics, vertical.layout, 0, &[targets.vertical_set], &[]);
        ip.push_constants(
            vertical.layout,
            pipeline::PUSH_STAGES,
            0,
            pipeline::push_constant_bytes(&push, pipeline::blur::PUSH_CONSTANT_SIZE),
        );
        ip.draw(3, 1, 0, 0);
        self.gpu_timer.mark(ip, "blur");
        self.gpu_timer.pass(ip, "menu");
        self.record_ui(ip, frame, late_calls, whole(extent));
        self.gpu_timer.mark(scene_pass.in_pass(), "menu");
        scene_pass.end();
    }
}

/// All of an `extent` target.
fn whole(extent: vk::Extent2D) -> vk::Rect2D {
    vk::Rect2D {
        offset: vk::Offset2D::default(),
        extent,
    }
}

/// The viewport over all of an `extent` target.
fn viewport(extent: vk::Extent2D) -> vk::Viewport {
    vk::Viewport {
        x: 0.0,
        y: 0.0,
        width: extent.width.nearest_as::<f32>(),
        height: extent.height.nearest_as::<f32>(),
        min_depth: 0.0,
        max_depth: 1.0,
    }
}

/// The frame (`image`, resting in `rest`) shrunk or copied into
/// `targets.copy`, left sampled; `targets.scratch` made ready to draw into.
fn copy_frame(
    rec: &mut majestix_vk::Recording<'_>,
    image: Texture,
    targets: &Targets,
    extent: vk::Extent2D,
) {
    let size = targets.size;
    RecordingOf::barrier(
        rec,
        &[
            Barrier::texture(image, Access::COLOR_WRITE, Access::COPY_READ),
            Barrier::discard(
                targets.copy,
                Access::COPY_WRITE | Access::SAMPLED_READ,
                Access::COPY_WRITE,
            ),
            Barrier::discard(
                targets.scratch,
                Access::COLOR_WRITE | Access::SAMPLED_READ,
                Access::COLOR_WRITE,
            ),
        ],
    );
    let of = |e: vk::Extent2D| Region::whole(Extent::new(e.width, e.height));
    if size == extent {
        rec.copy_texture(image, of(extent), targets.copy, of(size));
    } else {
        rec.blit_texture(image, of(extent), targets.copy, of(size), Filter::Linear);
    }
    let read = Barrier::texture(targets.copy, Access::COPY_WRITE, Access::SAMPLED_READ);
    RecordingOf::barrier(rec, &[read]);
}

/// The x axis: `targets.copy` blurred into `targets.scratch`, left sampled.
fn blur_x(rec: &mut majestix_vk::Recording<'_>, own: &Own, targets: &Targets, radius: f32) {
    let size = targets.size;
    {
        let desc = PassDesc {
            colors: &[X_AXIS],
            depth: None,
        };
        let mut pass = RecordingOf::begin_pass(rec, &targets.target, &desc);
        pass.bind_pipeline(own.horizontal.pipeline);
        pass.bind_descriptor_sets(
            vk::PipelineBindPoint::GRAPHICS,
            own.horizontal.layout,
            0,
            &[targets.copy_set],
            &[],
        );
        let push = [1.0 / size.width.nearest_as::<f32>(), 0.0, radius, 0.0];
        pass.push_constants(own.horizontal.layout, pipeline::PUSH_STAGES, 0, &push);
        pass.draw(3, 1, 0, 0);
    }
    let read = Barrier::texture(targets.scratch, Access::COLOR_WRITE, Access::SAMPLED_READ);
    RecordingOf::barrier(rec, &[read]);
}
