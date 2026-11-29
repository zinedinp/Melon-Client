//! What is sized with the presenter's swapchain (views, depth buffer,
//! framebuffers), and the settings the presenter makes it with.

use super::Renderer;
use ash::vk;
use melon_base::gfx::vk_util::PassStart;
use majestix_vk::{ImageDesc, MemoryUse, PresentConfig, Presenter, ViewDesc};
use numerobis::vulkan::swapchain::{Output, Pacing, PresentMode};

impl super::Swapchain {
    /// What the presenter makes swapchains with: UNORM, as vanilla's GL
    /// framebuffer stores colour (an `_SRGB` format would encode it a second
    /// time), copyable for the blur and screenshots where the surface allows.
    pub(super) fn present_config(&self) -> PresentConfig {
        PresentConfig {
            pacing: if self.vsync {
                Pacing::Vsync
            } else {
                Pacing::Uncapped
            },
            requested: self.requested,
            outputs: self.outputs.clone(),
            usage: vk::ImageUsageFlags::TRANSFER_SRC,
            local_dimming: true,
            dynamic_hdr: self.dynamic_hdr,
        }
    }
}

/// One image's targets, one for each way the scene's pass starts: the
/// passes are compatible, but a framebuffer is made for one.
pub(super) struct SceneTargets([majestix_vk::Target; 5]);

/// The starts [`SceneTargets`] holds a target for, in order.
const STARTS: [PassStart; 5] = [
    PassStart::Clear,
    PassStart::Overwrite,
    PassStart::SceneSplit,
    PassStart::Resume,
    PassStart::ResumeKeep,
];

impl SceneTargets {
    fn new(
        passes: &super::context::RenderPasses,
        color: majestix_vk::ImageView,
        depth: majestix_vk::ImageView,
    ) -> anyhow::Result<Self> {
        let target = |start| majestix_vk::Target::new(passes.get(start), &[color], Some(depth));
        Ok(Self([
            target(STARTS[0])?,
            target(STARTS[1])?,
            target(STARTS[2])?,
            target(STARTS[3])?,
            target(STARTS[4])?,
        ]))
    }

    /// The target `start`'s pass begins on.
    pub(super) fn get(&self, start: PassStart) -> &majestix_vk::Target {
        let start = if start == PassStart::Picture {
            PassStart::Clear
        } else {
            start
        };
        let at = STARTS.iter().position(|&s| s == start).expect("every start");
        &self.0[at]
    }
}

impl Renderer {
    /// The target the scene's pass `start` begins on, for image `image_index`.
    pub(super) fn scene_target(&self, image_index: usize, start: PassStart) -> &majestix_vk::Target {
        self.swapchain.targets[image_index].get(start)
    }

    /// The views, depth buffer, targets and what is sized with them,
    /// for `presenter`'s swapchain.
    pub(super) unsafe fn rebuild_targets(&mut self, presenter: &Presenter) -> anyhow::Result<()> {
        let Some((extent, format, output, mode)) = presenter.current() else {
            return Ok(());
        };
        // Anything but the scene's own SDR format goes through the output
        // pass: the frame draws into a scene image of the renderer's own.
        let offscreen = format != self.swapchain.format || !matches!(output, Output::Sdr(_));
        if let Some(asked) = self.swapchain.requested
            && asked != mode
        {
            melon_base::warn!("vulkan: present mode {asked} unavailable, presenting with {mode}");
        }
        // The old targets may still be drawn into by a frame in flight.
        // SAFETY: the queue, swapchain and sync objects are this device's, used from one thread.
        unsafe { self.device.device_wait_idle() }?;
        // SAFETY: made by this device, and no frame in flight uses it any more.
        unsafe { self.destroy_swapchain_resources() };
        self.swapchain.extent = extent;
        self.swapchain.present_mode = mode;
        self.swapchain.rest = if offscreen {
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
        } else {
            vk::ImageLayout::PRESENT_SRC_KHR
        };
        let images: Vec<vk::Image> = presenter.images().iter().map(|i| i.raw()).collect();
        if offscreen {
            let cache = self
                .pipeline_cache
                .as_ref()
                .map(super::pipeline_cache::PipelineCache::handle);
            self.output.build(self.swapchain.format, presenter, cache)?;
            #[cfg(feature = "hdr")]
            if let (Some(stats), Some(targets)) = (&mut self.hdr_stats, &self.output.targets) {
                stats.bind(targets.scene_view)?;
            }
            // The scene image is the renderer's own: always copyable.
            self.swapchain.can_copy = true;
            self.swapchain.images = images;
            melon_base::info!("renderer: output {output:?} in {format:?}, through the output pass");
            if self.output.settings.metadata.is_some()
                && !matches!(output, Output::Hdr10(_) | Output::ScRgb | Output::Bt2020Linear)
            {
                melon_base::warn!("renderer: HDR metadata asked for, but the swapchain fell back to {output:?}");
            }
        } else {
            self.swapchain.can_copy = presenter
                .usage()
                .contains(vk::ImageUsageFlags::TRANSFER_SRC);
            let layer = &self.layer.device;
            let mut views = Vec::with_capacity(images.len());
            for &image in presenter.images() {
                views.push(layer.create_image_view(&ViewDesc::d2(image))?);
            }
            // Kept at once, so a failure below leaves them to the next rebuild.
            self.swapchain.views = views;
            self.swapchain.images = images;
        }
        let layer = &self.layer.device;

        // Transient unless a post chain or culling reads it.
        let sampled = self.swapchain.depth_sampled;
        let mut desc = ImageDesc::d2(
            self.swapchain.depth_format,
            extent.width,
            extent.height,
            if sampled {
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED
            } else {
                vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                    | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT
            },
        );
        if !sampled {
            desc.memory = MemoryUse::Transient;
        }
        let depth = layer.create_image(&desc)?;
        let depth_view = match layer.create_image_view(&ViewDesc::d2(depth)) {
            Ok(view) => view,
            Err(e) => {
                layer.retire(depth);
                return Err(e.into());
            }
        };
        self.swapchain.depth = super::DepthImage(Some((depth, depth_view)));

        let mut targets = Vec::with_capacity(self.swapchain.images.len());
        for view in self.main_views() {
            targets.push(SceneTargets::new(&self.passes, view, depth_view)?);
        }
        self.swapchain.targets = targets;
        if let Some(ui_view) = self.output.targets.as_ref().map(|t| t.ui_view) {
            self.swapchain.ui_target = Some(majestix_vk::Target::new(
                &self.passes.clear,
                &[ui_view],
                Some(depth_view),
            )?);
        }
        self.resize_post()?;
        if let Some(occlusion) = &mut self.occlusion {
            // SAFETY: `device` is live, and the infos name only its own live handles.
            unsafe {
                occlusion.resize(
                    &self.device,
                    &self.mem_props,
                    self.swapchain.depth.image(),
                    self.swapchain.depth_format,
                    extent,
                )
            }?;
        }
        Ok(())
    }

    /// [`Self::rebuild_targets`] outside a frame (a post chain now reads depth).
    pub(super) unsafe fn rebuild_targets_now(&mut self) -> anyhow::Result<()> {
        let Some(presenter) = self.presenter.take() else {
            return Ok(());
        };
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let result = unsafe { self.rebuild_targets(&presenter) };
        self.presenter = Some(presenter);
        result
    }

    pub(super) unsafe fn destroy_swapchain_resources(&mut self) {
        self.blur.destroy_targets();
        self.post.release_sized();
        self.output.release_targets();
        #[cfg(feature = "hdr")]
        if let Some(stats) = &mut self.hdr_stats {
            stats.unbind();
        }
        if let Some(occlusion) = &mut self.occlusion {
            // SAFETY: made by this device, and no frame in flight uses it any more.
            unsafe { occlusion.release_sized(&self.device) };
        }
        // Each retires its framebuffer as it drops.
        self.swapchain.targets.clear();
        self.swapchain.ui_target = None;
        let layer = &self.layer.device;
        for view in self.swapchain.views.drain(..) {
            layer.retire(view);
        }
        self.swapchain.images.clear();
        if let Some((image, view)) = std::mem::take(&mut self.swapchain.depth).0 {
            layer.retire(view);
            layer.retire(image);
        }
    }

    /// Turns VSync on or off, recreating the swapchain if that changes it.
    pub fn set_vsync(&mut self, vsync: bool) -> anyhow::Result<()> {
        self.set_present(vsync, self.swapchain.requested)
    }

    /// VSync and, when `requested` is set, the present mode by name; the
    /// next frame makes the swapchain with them.
    pub fn set_present(
        &mut self,
        vsync: bool,
        requested: Option<PresentMode>,
    ) -> anyhow::Result<()> {
        if (vsync, requested) == (self.swapchain.vsync, self.swapchain.requested) {
            return Ok(());
        }
        self.swapchain.vsync = vsync;
        self.swapchain.requested = requested;
        let config = self.swapchain.present_config();
        if let Some(presenter) = &mut self.presenter {
            presenter.set_config(config);
        }
        Ok(())
    }

    /// Full HDR's light groups (SDR and light HDR leave them at 1).
    pub fn set_light_gains(&mut self, gains: super::globals::LightGains) {
        self.light_gains = gains;
    }

    /// The HDR output: what to ask the presenter for, and how the output
    /// pass codes it. A new swapchain follows when the outputs change.
    pub fn set_output(&mut self, settings: super::output::OutputSettings) {
        if settings == self.output.settings {
            return;
        }
        let dynamic_hdr = matches!(settings.tone, Some(super::output::ToneCurve::Hdr10PlusDisplay { .. }));
        let outputs_changed = settings.wishes != self.swapchain.outputs || dynamic_hdr != self.swapchain.dynamic_hdr;
        self.swapchain.outputs.clone_from(&settings.wishes);
        self.swapchain.dynamic_hdr = dynamic_hdr;
        if let Some(presenter) = &mut self.presenter {
            if outputs_changed {
                presenter.set_config(self.swapchain.present_config());
            }
            presenter.set_hdr_metadata(settings.metadata);
        }
        self.output.settings = settings;
    }

    /// The frame's colour attachments, one per swapchain image: the
    /// swapchain's own, or the HDR output's scene image for each.
    pub(super) fn main_views(&self) -> Vec<majestix_vk::ImageView> {
        match &self.output.targets {
            Some(t) => vec![t.scene_view; self.swapchain.images.len()],
            None => self.swapchain.views.clone(),
        }
    }

    /// The image the frame draws into for swapchain image `index`.
    pub(super) fn main_image(&self, swapchain_image: majestix_vk::Image) -> majestix_vk::Image {
        self.output
            .targets
            .as_ref()
            .map_or(swapchain_image, |t| t.scene)
    }

    /// [`Self::main_image`] as a raw handle, by swapchain image index.
    pub(super) fn main_raw(&self, index: usize) -> vk::Image {
        match &self.output.targets {
            Some(t) => t.scene.raw(),
            None => self.swapchain.images[index],
        }
    }

    /// The present mode in use, for F3: `fifo`, `immediate` or `mailbox`.
    pub fn present_mode_name(&self) -> &'static str {
        self.swapchain.present_mode.name()
    }

    /// The window's new size; the next frame makes the swapchain for it.
    pub fn resize(&mut self, width: u32, height: u32) -> anyhow::Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        self.swapchain.window = vk::Extent2D { width, height };
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
        Ok(())
    }
}
