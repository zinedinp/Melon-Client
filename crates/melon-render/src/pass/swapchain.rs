//! What is sized with the presenter's swapchain (views, depth buffer,
//! framebuffers), and the settings the presenter makes it with.

use crate::Renderer;
use crate::SwapchainFlag;
use ash::vk;
use majestix_vk::{ImageDesc, MemoryUse, PresentConfig, Presenter, ViewDesc};
use melon_base::gfx::vulkan::vk_util::PassStart;
use numerobis::vulkan::swapchain::{Output, Pacing, PresentMode};

impl crate::Swapchain {
    /// What the presenter makes swapchains with: UNORM, as vanilla's GL
    /// framebuffer stores colour (an `_SRGB` format would encode it a second
    /// time), copyable for the blur and screenshots where the surface allows.
    pub(crate) fn present_config(&self) -> PresentConfig {
        PresentConfig {
            pacing: if self.flags.on(SwapchainFlag::Vsync) {
                Pacing::Vsync
            } else {
                Pacing::Uncapped
            },
            requested: self.requested,
            outputs: self.outputs.clone(),
            usage: vk::ImageUsageFlags::TRANSFER_SRC,
            local_dimming: true,
            dynamic_hdr: self.flags.on(SwapchainFlag::DynamicHdr),
        }
    }
}

/// One image's targets, one for each way the scene's pass starts: the
/// passes are compatible, but a framebuffer is made for one.
pub(crate) struct SceneTargets([majestix_vk::Target; 5]);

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
        passes: &crate::setup::RenderPasses,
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
    pub(crate) fn get(&self, start: PassStart) -> &majestix_vk::Target {
        let start = if start == PassStart::Picture {
            PassStart::Clear
        } else {
            start
        };
        let at = STARTS
            .iter()
            .position(|&s| s == start)
            .expect("every start");
        &self.0[at]
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// The target the scene's pass `start` begins on, for image `image_index`.
    pub(crate) fn scene_target(
        &self,
        image_index: usize,
        start: PassStart,
    ) -> &majestix_vk::Target {
        self.swapchain.targets[image_index].get(start)
    }

    /// The views, depth buffer, targets and what is sized with them,
    /// for `presenter`'s swapchain. The old ones retire: frames in flight
    /// keep drawing into them.
    pub(crate) fn rebuild_targets(&mut self, presenter: &Presenter) -> anyhow::Result<()> {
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
        self.destroy_swapchain_resources();
        self.swapchain.extent = extent;
        self.swapchain.present_mode = mode;
        self.swapchain.rest = if offscreen {
            vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL
        } else {
            vk::ImageLayout::PRESENT_SRC_KHR
        };
        let images = presenter.images().to_vec();
        if offscreen {
            let cache = self
                .pipeline_cache
                .as_ref()
                .map(crate::pipeline::cache::PipelineCache::handle);
            self.hdr
                .output
                .build(self.swapchain.format, presenter, cache)?;
            #[cfg(feature = "hdr")]
            if let (Some(stats), Some(targets)) = (&mut self.hdr.stats, &self.hdr.output.targets) {
                stats.bind(targets.scene_view)?;
            }
            // The scene image is the renderer's own: always copyable.
            self.swapchain.flags.set(SwapchainFlag::CanCopy, true);
            self.swapchain.images = images;
            melon_base::info!("renderer: output {output:?} in {format:?}, through the output pass");
            if self.hdr.output.settings.metadata.is_some()
                && !matches!(
                    output,
                    Output::Hdr10(_) | Output::ScRgb | Output::Bt2020Linear
                )
            {
                melon_base::warn!(
                    "renderer: HDR metadata asked for, but the swapchain fell back to {output:?}"
                );
            }
        } else {
            self.swapchain.flags.set(
                SwapchainFlag::CanCopy,
                presenter
                    .usage()
                    .contains(vk::ImageUsageFlags::TRANSFER_SRC),
            );
            let layer = &self.layer.device;
            let mut views = Vec::with_capacity(images.len());
            for &image in presenter.images() {
                views.push(layer.create_image_view(&ViewDesc::d2(image))?);
            }
            // Kept at once, so a failure below leaves them to the next rebuild.
            self.swapchain.views = views;
            self.swapchain.images = images;
        }
        let (depth, depth_view) = self.create_depth(extent)?;
        self.swapchain.depth = crate::DepthImage(Some((depth, depth_view)));

        let mut targets = Vec::with_capacity(self.swapchain.images.len());
        for view in self.main_views() {
            targets.push(SceneTargets::new(&self.passes, view, depth_view)?);
        }
        self.swapchain.targets = targets;
        if let Some(ui_view) = self.hdr.output.targets.as_ref().map(|t| t.ui_view) {
            self.swapchain.ui_target = Some(majestix_vk::Target::new(
                &self.passes.clear,
                &[ui_view],
                Some(depth_view),
            )?);
        }
        self.resize_post()?;
        if let Some(occlusion) = &mut self.cull.occlusion {
            occlusion.resize(depth, extent)?;
        }
        if let Some(pack) = &mut self.pack {
            pack.resize(extent)?;
        }
        Ok(())
    }

    /// The depth buffer for `extent`: transient unless a post chain or
    /// culling reads it.
    fn create_depth(
        &self,
        extent: vk::Extent2D,
    ) -> anyhow::Result<(majestix_vk::Image, majestix_vk::ImageView)> {
        let layer = &self.layer.device;
        let sampled = self.swapchain.flags.on(SwapchainFlag::DepthSampled);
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
        match layer.create_image_view(&ViewDesc::d2(depth)) {
            Ok(view) => Ok((depth, view)),
            Err(e) => {
                layer.retire(depth);
                Err(e.into())
            }
        }
    }

    /// [`Self::rebuild_targets`] outside a frame (a post chain now reads depth).
    pub(crate) fn rebuild_targets_now(&mut self) -> anyhow::Result<()> {
        let Some(presenter) = self.presenter.take() else {
            return Ok(());
        };
        let result = self.rebuild_targets(&presenter);
        self.presenter = Some(presenter);
        result
    }

    /// Retires what is sized with the swapchain.
    pub(crate) fn destroy_swapchain_resources(&mut self) {
        self.blur.destroy_targets();
        self.post.release_sized();
        if let Some(pack) = &mut self.pack {
            pack.release_sized();
        }
        self.hdr.output.release_targets();
        #[cfg(feature = "hdr")]
        if let Some(stats) = &mut self.hdr.stats {
            stats.unbind();
        }
        if let Some(occlusion) = &mut self.cull.occlusion {
            occlusion.release_sized();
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

    /// `VSync` and, when `requested` is set, the present mode by name; the
    /// next frame makes the swapchain with them.
    pub fn set_present(&mut self, vsync: bool, requested: Option<PresentMode>) {
        if (vsync, requested)
            == (
                self.swapchain.flags.on(SwapchainFlag::Vsync),
                self.swapchain.requested,
            )
        {
            return;
        }
        self.swapchain.flags.set(SwapchainFlag::Vsync, vsync);
        self.swapchain.requested = requested;
        let config = self.swapchain.present_config();
        if let Some(presenter) = &mut self.presenter {
            presenter.set_config(config);
        }
    }

    /// Full HDR's light groups (SDR and light HDR leave them at 1).
    pub fn set_light_gains(&mut self, gains: crate::memory::globals::LightGains) {
        self.light_gains = gains;
    }

    /// The block light gain world frames take: full HDR's, else 1.
    pub fn block_gain(&self) -> f32 {
        if self.hdr.surface_info.hdr_scene {
            self.light_gains.block
        } else {
            1.0
        }
    }

    /// The HDR output: what to ask the presenter for, and how the output
    /// pass codes it. A new swapchain follows when the outputs change.
    pub fn set_output(&mut self, settings: crate::hdr::output::OutputSettings) {
        if settings == self.hdr.output.settings {
            return;
        }
        let dynamic_hdr = matches!(
            settings.tone,
            Some(crate::hdr::output::ToneCurve::Hdr10PlusDisplay { .. })
        );
        let outputs_changed = settings.wishes != self.swapchain.outputs
            || dynamic_hdr != self.swapchain.flags.on(SwapchainFlag::DynamicHdr);
        self.swapchain.outputs.clone_from(&settings.wishes);
        self.swapchain
            .flags
            .set(SwapchainFlag::DynamicHdr, dynamic_hdr);
        if let Some(presenter) = &mut self.presenter {
            if outputs_changed {
                presenter.set_config(self.swapchain.present_config());
            }
            presenter.set_hdr_metadata(settings.metadata);
        }
        self.hdr.output.settings = settings;
    }

    /// The frame's colour attachments, one per swapchain image: the
    /// swapchain's own, or the HDR output's scene image for each.
    pub(crate) fn main_views(&self) -> Vec<majestix_vk::ImageView> {
        match &self.hdr.output.targets {
            Some(t) => vec![t.scene_view; self.swapchain.images.len()],
            None => self.swapchain.views.clone(),
        }
    }

    /// The image the frame draws into for swapchain image `index`.
    pub(crate) fn main_image(&self, swapchain_image: majestix_vk::Image) -> majestix_vk::Image {
        self.hdr
            .output
            .targets
            .as_ref()
            .map_or(swapchain_image, |t| t.scene)
    }

    /// The present mode in use, for F3: `fifo`, `immediate` or `mailbox`.
    pub fn present_mode_name(&self) -> &'static str {
        self.swapchain.present_mode.name()
    }

    /// The window's new size; the next frame makes the swapchain for it.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.swapchain.window = vk::Extent2D { width, height };
        if let Some(presenter) = &mut self.presenter {
            presenter.invalidate();
        }
    }
}
