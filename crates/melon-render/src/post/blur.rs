//! The menu background blur (`Screen.extractBlurredBackground`). The
//! frame is copied (or shrunk) into an image of its own and blurred along
//! x into a second through majestix-vk; the y axis is drawn into the
//! swapchain in the frame's own render pass.

use crate::SwapchainFlag;
use crate::{Frame, Renderer, pipeline};
use ash::vk;
use majestix_vk::{
    Attachment, Barriers, Binding, Descriptor, DescriptorSet, DescriptorSetLayout, Graphics,
    ImageBarrier, ImageDesc, ImageView, Pass, Pipeline, PipelineLayout, Sampler, Scope, Shader,
    Target, ViewDesc, Write,
};
use melon_base::gfx::quad::DrawCall;
use miraculix::cast::Cast;

/// What blurring needs besides the swapchain.
pub(crate) struct Blur {
    /// majestix-vk's part; given up in [`Self::destroy`], before the device goes.
    own: Option<Own>,
    /// Built for the frame's own render pass, which draws the y axis.
    vertical: pipeline::Pass,
    /// The texture set's layout, which `vertical` samples with.
    vertical_layout: DescriptorSetLayout,
    /// The renderer's sampler [`Targets::vertical_set`] names.
    vertical_sampler: Sampler,
    /// Whether the frame is blurred at half size.
    halve: bool,
    targets: Option<Targets>,
}

/// The x axis's pass and what it draws with.
struct Own {
    device: majestix_vk::Device,
    /// One colour attachment: draws into [`Targets::scratch`].
    pass: Pass,
    horizontal: Pipeline,
    layout: PipelineLayout,
    set_layout: DescriptorSetLayout,
    sampler: Sampler,
}

struct Targets {
    /// The swapchain's size they were made for.
    extent: vk::Extent2D,
    /// Their own: half of it, or all of it without [`Blur::halve`].
    size: vk::Extent2D,
    /// The frame, shrunk or copied out of the swapchain image.
    copy: majestix_vk::Image,
    /// The frame blurred along x.
    scratch: majestix_vk::Image,
    /// Draws into `scratch` with [`Blur::pass`].
    target: Target,
    /// Samples `copy` for [`Blur::horizontal`].
    copy_set: DescriptorSet,
    /// Samples `scratch` for [`Blur::vertical`].
    vertical_set: DescriptorSet,
    /// What the sets and `target` name, retired with them.
    views: [ImageView; 2],
}

impl Blur {
    /// The physical device tells whether `format` can be blitted down to half size.
    pub(crate) fn new(
        layer: &majestix_vk::Device,
        format: vk::Format,
        frame_pass: &Pass,
        set_layout: DescriptorSetLayout,
        sampler: Sampler,
        cache: Option<majestix_vk::PipelineCache>,
    ) -> anyhow::Result<Self> {
        let pass = Pass::new(layer, &[Attachment::cleared(format)], None)?;
        let own_layout = layer.create_descriptor_set_layout(&[Binding {
            binding: 0,
            ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
            count: 1,
            stages: vk::ShaderStageFlags::FRAGMENT,
        }])?;
        let layout = layer.create_pipeline_layout(
            &[own_layout],
            &[vk::PushConstantRange {
                stage_flags: vk::ShaderStageFlags::FRAGMENT,
                offset: 0,
                size: pipeline::blur::PUSH_CONSTANT_SIZE,
            }],
        )?;
        let vert = layer.create_shader(&pipeline::blur::VERT_SPV)?;
        let frag = match layer.create_shader(&pipeline::blur::FRAG_SPV) {
            Ok(frag) => frag,
            Err(e) => {
                layer.retire(vert);
                return Err(e.into());
            }
        };
        let mut desc = Graphics::new(layout, Shader::main(vert), Some(Shader::main(frag)));
        desc.blend = &[majestix_vk::render::pipeline::OPAQUE];
        desc.dynamic = &[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        desc.cache = cache;
        let horizontal = layer.create_graphics_pipeline(&pass, &desc);
        layer.retire(vert);
        layer.retire(frag);
        let sampler_info = vk::SamplerCreateInfo::default()
            .mag_filter(vk::Filter::LINEAR)
            .min_filter(vk::Filter::LINEAR)
            .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        let vertical = pipeline::blur::create(layer, frame_pass, set_layout)?;
        let features = layer.format_properties(format).optimal_tiling_features;
        let halve = features.contains(
            vk::FormatFeatureFlags::BLIT_SRC
                | vk::FormatFeatureFlags::BLIT_DST
                | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
        );
        Ok(Self {
            own: Some(Own {
                device: layer.clone(),
                pass,
                horizontal: horizontal?,
                layout,
                set_layout: own_layout,
                sampler: layer.create_sampler(&sampler_info)?,
            }),
            vertical,
            vertical_layout: set_layout,
            vertical_sampler: sampler,
            halve,
            targets: None,
        })
    }

    pub(crate) fn destroy(&mut self) {
        self.destroy_targets();
        if let Some(own) = self.own.take() {
            self.vertical.retire(&own.device);
            own.device.retire(own.horizontal);
            own.device.retire(own.layout);
            own.device.retire(own.set_layout);
            own.device.retire(own.sampler);
        }
    }

    /// Retires the images and what names them: the frames in flight that
    /// sample them keep them until they are done.
    pub(crate) fn destroy_targets(&mut self) {
        if let Some(targets) = self.targets.take() {
            let Targets {
                copy,
                scratch,
                target,
                copy_set,
                vertical_set,
                views,
                ..
            } = targets;
            drop(target);
            if let Some(own) = &self.own {
                own.device.retire(copy_set);
                own.device.retire(vertical_set);
                for view in views {
                    own.device.retire(view);
                }
                own.device.retire(copy);
                own.device.retire(scratch);
            }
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
        let image =
            |usage| device.create_image(&ImageDesc::d2(format, size.width, size.height, usage));
        let copy = image(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)?;
        let scratch = image(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)?;
        let copy_view = device.create_image_view(&ViewDesc::d2(copy))?;
        let scratch_view = device.create_image_view(&ViewDesc::d2(scratch))?;
        let target = Target::new(&own.pass, &[scratch_view], None)?;
        let copy_set = device.create_descriptor_set(
            own.set_layout,
            &[Write::new(0, Descriptor::sampled(copy_view, own.sampler))],
        )?;
        let vertical_set = device.create_descriptor_set(
            self.vertical_layout,
            &[Write::new(
                0,
                Descriptor::sampled(scratch_view, self.vertical_sampler),
            )],
        )?;
        self.targets = Some(Targets {
            extent,
            size,
            copy,
            scratch,
            target,
            copy_set,
            vertical_set,
            views: [copy_view, scratch_view],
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
        image: majestix_vk::Image,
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
        copy_frame(rec, (image, self.swapchain.rest), targets, extent);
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
        scene_pass.begin(start, self.scene_target(image_index, start), &[]);
        let ip = scene_pass.in_pass();
        ip.set_viewport(0, &[viewport(extent)]);
        ip.set_scissor(0, &[whole(extent)]);
        ip.bind_pipeline(vertical.pipeline);
        let graphics = vk::PipelineBindPoint::GRAPHICS;
        ip.bind_descriptor_sets(graphics, vertical.layout, 0, &[targets.vertical_set], &[]);
        ip.push_constants(
            vertical.layout,
            vk::ShaderStageFlags::FRAGMENT,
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

/// Colour attachment writes.
fn drawn() -> Scope {
    Scope::new(
        vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
    )
}

/// Fragment shader samples.
fn sampled() -> Scope {
    Scope::new(
        vk::PipelineStageFlags2::FRAGMENT_SHADER,
        vk::AccessFlags2::SHADER_SAMPLED_READ,
    )
}

/// The frame (`image`, resting in `rest`) shrunk or copied into
/// `targets.copy`, left sampled; `targets.scratch` made ready to draw into.
fn copy_frame(
    rec: &mut majestix_vk::Recording<'_>,
    (image, rest): (majestix_vk::Image, vk::ImageLayout),
    targets: &Targets,
    extent: vk::Extent2D,
) {
    let size = targets.size;
    let read = Scope::new(
        vk::PipelineStageFlags2::COPY,
        vk::AccessFlags2::TRANSFER_READ,
    );
    let written = Scope::new(
        vk::PipelineStageFlags2::COPY,
        vk::AccessFlags2::TRANSFER_WRITE,
    );
    let undefined = vk::ImageLayout::UNDEFINED;
    let (src, dst, shader) = (
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
    );
    rec.barrier(&Barriers {
        images: &[
            ImageBarrier::whole(image, drawn(), read, rest, src),
            ImageBarrier::whole(targets.copy, Scope::NONE, written, undefined, dst),
        ],
        ..Barriers::default()
    });
    let layer = vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    };
    let corner = |e: vk::Extent2D| vk::Offset3D {
        x: e.width.wrapping_as::<i32>(),
        y: e.height.wrapping_as::<i32>(),
        z: 1,
    };
    if size == extent {
        rec.copy_image(
            image,
            src,
            targets.copy,
            dst,
            &[vk::ImageCopy {
                src_subresource: layer,
                src_offset: vk::Offset3D::default(),
                dst_subresource: layer,
                dst_offset: vk::Offset3D::default(),
                extent: targets.copy.extent(),
            }],
        );
    } else {
        rec.blit_image(
            image,
            src,
            targets.copy,
            dst,
            &[vk::ImageBlit {
                src_subresource: layer,
                src_offsets: [vk::Offset3D::default(), corner(extent)],
                dst_subresource: layer,
                dst_offsets: [vk::Offset3D::default(), corner(size)],
            }],
            vk::Filter::LINEAR,
        );
    }
    rec.barrier(&Barriers {
        images: &[
            ImageBarrier::whole(targets.copy, written, sampled(), dst, shader),
            ImageBarrier::whole(
                targets.scratch,
                Scope::NONE,
                drawn(),
                undefined,
                vk::ImageLayout::ATTACHMENT_OPTIMAL,
            ),
        ],
        ..Barriers::default()
    });
}

/// The x axis: `targets.copy` blurred into `targets.scratch`, left sampled.
fn blur_x(rec: &mut majestix_vk::Recording<'_>, own: &Own, targets: &Targets, radius: f32) {
    let size = targets.size;
    {
        let clear = vk::ClearValue::default();
        let mut pass = rec.begin_pass(&targets.target, &[clear]);
        pass.set_viewport(0, &[viewport(size)]);
        pass.set_scissor(0, &[whole(size)]);
        pass.bind_pipeline(own.horizontal);
        pass.bind_descriptor_sets(
            vk::PipelineBindPoint::GRAPHICS,
            own.layout,
            0,
            &[targets.copy_set],
            &[],
        );
        let push = [1.0 / size.width.nearest_as::<f32>(), 0.0, radius, 0.0];
        pass.push_constants(own.layout, vk::ShaderStageFlags::FRAGMENT, 0, &push);
        pass.draw(3, 1, 0, 0);
    }
    rec.barrier(&Barriers {
        images: &[ImageBarrier::whole(
            targets.scratch,
            drawn(),
            sampled(),
            vk::ImageLayout::ATTACHMENT_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        )],
        ..Barriers::default()
    });
}
