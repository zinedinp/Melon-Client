//! The menu background blur (`Screen.extractBlurredBackground`). The
//! frame is copied (or shrunk) into a texture of its own and blurred along
//! x into a second; the y axis is drawn into the frame's image in its own
//! pass.

use majestix_core::backend::{
    Backend, Barrier, Commands, Device as _, InPass as _, Recording as _, Resource, View,
};
use majestix_core::desc::{
    Access, Extent, Filter, Format, Load, PassDesc, Region, SamplerDesc, Store, TextureDesc,
    TextureUsage,
};
use majestix_vk::Vulkan;

use crate::SwapchainFlag;
use crate::pipeline::Formats;
use crate::{Frame, Renderer, pipeline};
use melon_base::gfx::quad::DrawCall;
use miraculix::cast::Cast;
use crate::query::Timer as _;

/// What blurring needs besides the frame's image.
pub(crate) struct Blur<B: Backend = Vulkan> {
    /// Given up in [`Self::destroy`], before the device goes.
    own: Option<Own<B>>,
    /// Built for the frame's own pass, which draws the y axis.
    vertical: B::Pipeline,
    /// The renderer's sampler [`Targets::vertical_set`] names.
    vertical_sampler: B::Sampler,
    /// Whether the frame is blurred at half size.
    halve: bool,
    targets: Option<Targets<B>>,
}

/// The x axis's pipeline and what it draws with.
struct Own<B: Backend> {
    device: B::Device,
    horizontal: B::Pipeline,
    sampler: B::Sampler,
}

struct Targets<B: Backend> {
    /// The frame's size they were made for.
    extent: Extent,
    /// Their own: half of it, or all of it without [`Blur::halve`].
    size: Extent,
    /// The frame, shrunk or copied out of its image.
    copy: B::Texture,
    /// The frame blurred along x.
    scratch: B::Texture,
    /// Draws into `scratch`.
    target: B::Target,
    /// Samples `copy` for [`Own::horizontal`].
    copy_set: B::BindSet,
    /// Samples `scratch` for [`Blur::vertical`].
    vertical_set: B::BindSet,
}

impl<B: Backend> Targets<B> {
    /// The frames in flight that sample them keep them until they are done.
    fn retire(self, device: &B::Device) {
        device.retire_target(self.target);
        device.retire_bind_set(self.copy_set);
        device.retire_bind_set(self.vertical_set);
        device.retire_texture(self.copy);
        device.retire_texture(self.scratch);
    }
}

/// What the x axis does with `scratch`, all of which it draws.
const X_AXIS: (Load, Store) = (Load::DontCare, Store::Keep);

impl<B: Backend> Blur<B> {
    /// The pipelines from `shaders` (`blur.vert`, `blur.frag`): the x axis's
    /// for textures of `format`, the y axis's for the frame's `frame`;
    /// halved where `format` blits linearly.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    pub(crate) fn new(
        device: &B::Device,
        format: Format,
        frame: Formats,
        sampler: B::Sampler,
        shaders: (&B::ShaderCode, &B::ShaderCode),
    ) -> anyhow::Result<Self> {
        let color = Formats {
            color: format,
            depth: None,
        };
        let horizontal = pipeline::blur::create::<B>(device, color, shaders)?;
        let vertical = pipeline::blur::create::<B>(device, frame, shaders)?;
        let linear = SamplerDesc {
            mag: Filter::Linear,
            min: Filter::Linear,
            ..SamplerDesc::default()
        };
        Ok(Self {
            own: Some(Own {
                device: device.clone(),
                horizontal,
                sampler: device.create_sampler(&linear)?,
            }),
            vertical,
            vertical_sampler: sampler,
            halve: device.can_blit(format, Filter::Linear),
            targets: None,
        })
    }

    pub(crate) fn destroy(&mut self) {
        self.destroy_targets();
        if let Some(own) = self.own.take() {
            own.device.retire_pipeline(self.vertical);
            own.device.retire_pipeline(own.horizontal);
            own.device.retire_sampler(own.sampler);
        }
    }

    /// Retires the textures and what names them: the frames in flight that
    /// sample them keep them until they are done.
    pub(crate) fn destroy_targets(&mut self) {
        if let (Some(targets), Some(own)) = (self.targets.take(), &self.own) {
            targets.retire(&own.device);
        }
    }

    /// The textures for `extent`, made if the last frame had none or
    /// another size.
    fn ensure_targets(&mut self, format: Format, extent: Extent) -> anyhow::Result<()> {
        if self.targets.as_ref().is_some_and(|t| t.extent == extent) {
            return Ok(());
        }
        self.destroy_targets();
        let own = self
            .own
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the blur was destroyed"))?;
        let device = &own.device;
        let size = if self.halve {
            Extent::new(extent.width.div_ceil(2), extent.height.div_ceil(2))
        } else {
            extent
        };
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

impl<P: crate::Platform> Renderer<P> {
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

    /// Everything after the scene's pass: the frame's `image` blurred
    /// into itself, then the UI drawn over it.
    pub(crate) fn record_blur(
        &self,
        scene_pass: &mut crate::pass::scene::ScenePass<'_, '_, P::B>,
        image: crate::TexOf<P>,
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
        copy_frame::<P::B>(rec, image, targets, extent);
        let radius = if halved {
            (radius / 2.0).floor()
        } else {
            radius
        };
        blur_x::<P::B>(rec, own, targets, radius);

        // The y axis, straight into the frame's image in its own pass.
        let push = [0.0, 1.0 / size.height.nearest_as::<f32>(), radius, 0.0];
        // The label opened outside the pass closes outside it.
        self.gpu_timer.close_pass(scene_pass.recording());
        let start = melon_base::gfx::vulkan::vk_util::PassStart::Overwrite;
        let target = self.scene_target(image_index);
        scene_pass.begin(start, &crate::pass::scene::Into::Scene(target, [0.0; 4]));
        let ip = scene_pass.in_pass();
        Self::set_view(ip, extent);
        ip.bind_pipeline(self.blur.vertical);
        ip.bind_set(0, &targets.vertical_set, &[]);
        ip.push_bytes(
            0,
            pipeline::push_constant_bytes(&push, pipeline::blur::PUSH_CONSTANT_SIZE),
        );
        ip.draw(3, 1, 0, 0);
        self.gpu_timer.mark_in(ip, "blur");
        self.gpu_timer.pass_in(ip, "menu");
        self.record_ui(ip, frame, late_calls);
        self.gpu_timer.mark_in(scene_pass.in_pass(), "menu");
        scene_pass.end();
    }
}

/// The frame (`image`) shrunk or copied into `targets.copy`, left sampled;
/// `targets.scratch` made ready to draw into.
fn copy_frame<B: Backend>(
    rec: &mut B::Recording<'_>,
    image: B::Texture,
    targets: &Targets<B>,
    extent: Extent,
) {
    let size = targets.size;
    rec.barrier(&[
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
    ]);
    if size == extent {
        rec.copy_texture(image, Region::whole(extent), targets.copy, Region::whole(size));
    } else {
        rec.blit_texture(
            image,
            Region::whole(extent),
            targets.copy,
            Region::whole(size),
            Filter::Linear,
        );
    }
    rec.barrier(&[Barrier::texture(
        targets.copy,
        Access::COPY_WRITE,
        Access::SAMPLED_READ,
    )]);
}

/// The x axis: `targets.copy` blurred into `targets.scratch`, left sampled.
fn blur_x<B: Backend>(
    rec: &mut B::Recording<'_>,
    own: &Own<B>,
    targets: &Targets<B>,
    radius: f32,
) {
    let size = targets.size;
    {
        let desc = PassDesc {
            colors: &[X_AXIS],
            depth: None,
        };
        let mut pass = rec.begin_pass(&targets.target, &desc);
        pass.bind_pipeline(own.horizontal);
        pass.bind_set(0, &targets.copy_set, &[]);
        let push = [1.0 / size.width.nearest_as::<f32>(), 0.0, radius, 0.0];
        pass.push(0, &push);
        pass.draw(3, 1, 0, 0);
        pass.end();
    }
    rec.barrier(&[Barrier::texture(
        targets.scratch,
        Access::COLOR_WRITE,
        Access::SAMPLED_READ,
    )]);
}
