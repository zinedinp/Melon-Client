//! Vulkan's way to the window: the swapchain's present config and, while
//! the swapchain isn't the scene's SDR, the HDR output pass the frame draws
//! in front of; full HDR's frame statistics for HDR10+.

#[cfg(test)]
mod check;
mod pass;
#[cfg(feature = "hdr")]
mod stats;

use ash::vk;
#[cfg(feature = "hdr")]
use majestix_core::desc::Extent;
use majestix_core::desc::Format;
use majestix_vk::{PresentConfig, Presenter, Texture, Vulkan};
use melon_render::hdr::output::{
    ActiveOutput, HdrPattern, Output, OutputSettings, SurfaceInfo, ToneCurve,
};
use melon_render::output::{Layers, Pacing, PresentMode};
use melon_render::platform::Started;
use numerobis::vulkan::color_space::ColorSpace;
use numerobis::vulkan::swapchain::Pacing as Shown;
use numerobis::vulkan::swapchain::PresentMode as VkPresentMode;

#[cfg(feature = "hdr")]
pub use pass::HdrShot;

/// The HDR output and what it knows of the display.
pub struct HdrOutput {
    pass: pass::OutputPass,
    /// Full HDR's frame statistics for the HDR10+ curve.
    #[cfg(feature = "hdr")]
    stats: Option<stats::HdrStats>,
    surface: SurfaceInfo,
    /// The swapchain's images and size while the pass codes into them.
    images: Vec<majestix_vk::Image>,
    extent: vk::Extent2D,
}

impl HdrOutput {
    /// The output for what `started` brought up; `hdr_scene`: the scene is
    /// drawn in 16-bit float.
    pub(crate) fn new(
        started: &Started<crate::VulkanPlatform>,
        hdr_scene: bool,
    ) -> anyhow::Result<Self> {
        let presenter = &started.presenter;
        Ok(Self {
            pass: pass::OutputPass::new(&started.device)?,
            #[cfg(feature = "hdr")]
            stats: hdr_scene
                .then(|| stats::HdrStats::new(&started.device, &started.frames))
                .transpose()?,
            surface: SurfaceInfo {
                color_spaces: started.kept.color_spaces,
                hdr_metadata: presenter.hdr_metadata_supported(),
                offered: surface_formats(presenter),
                local_dimming: presenter.local_dimming_supported(),
                hdr_scene,
            },
            images: Vec::new(),
            extent: vk::Extent2D::default(),
        })
    }

    /// The HDR10+ curve from what this slot's last frame counted.
    #[cfg(feature = "hdr")]
    fn read_hdr10_plus(&mut self, frame: &majestix_vk::Frame<'_>, presenter: &mut Presenter) {
        let settings = &self.pass.settings;
        if dynamic_tone(settings)
            && let Some(stats) = &mut self.stats
            && let Some(mut curve) = stats.read(frame, settings.peak)
        {
            // HDR10+'s first application version, as its displays take it.
            curve.application_version = 1;
            let to_display = matches!(settings.tone, Some(ToneCurve::Hdr10PlusDisplay { .. }))
                && presenter.set_hdr10_plus(&curve.to_t35());
            self.pass.dynamic = (!to_display).then_some(curve);
        }
    }
}

/// The surface's formats and colour spaces.
fn surface_formats(presenter: &Presenter) -> Vec<(Option<Format>, Option<ColorSpace>)> {
    let formats = presenter.surface_formats().unwrap_or_default();
    formats
        .iter()
        .map(|f| {
            (
                majestix_vk::format::to_desc(f.format),
                ColorSpace::from_raw(f.color_space.as_raw().cast_unsigned()),
            )
        })
        .collect()
}

/// HDR10+'s metadata goes to the display: through DXGI.
fn dynamic_hdr(settings: &OutputSettings) -> bool {
    matches!(settings.tone, Some(ToneCurve::Hdr10PlusDisplay { .. }))
}

/// Whether the tone curve is HDR10+'s, counted from each frame.
#[cfg(feature = "hdr")]
fn dynamic_tone(settings: &OutputSettings) -> bool {
    matches!(
        settings.tone,
        Some(ToneCurve::Hdr10Plus | ToneCurve::Hdr10PlusDisplay { .. })
    )
}

/// An image made by hand as a texture.
fn borrowed(image: majestix_vk::Image, view: majestix_vk::ImageView) -> anyhow::Result<Texture> {
    Texture::borrowed(image, view)
        .ok_or_else(|| anyhow::anyhow!("no neutral name for {:?}", image.format()))
}

impl melon_render::output::Output<Vulkan> for HdrOutput {
    #[cfg(feature = "hdr")]
    type Shot = HdrShot;
    #[cfg(not(feature = "hdr"))]
    type Shot = std::convert::Infallible;

    /// UNORM unless an HDR output is wished for, as vanilla's GL
    /// framebuffer stores colour (an `_SRGB` format would encode it a second
    /// time), copyable for the blur and screenshots where the surface allows.
    fn configure(&self, presenter: &mut Presenter, pacing: Pacing) {
        let settings = &self.pass.settings;
        presenter.set_config(PresentConfig {
            pacing: if pacing.vsync {
                Shown::Vsync
            } else {
                Shown::Uncapped
            },
            requested: pacing.requested.map(to_vulkan),
            outputs: settings.wishes.clone(),
            usage: vk::ImageUsageFlags::TRANSFER_SRC,
            local_dimming: true,
            dynamic_hdr: dynamic_hdr(settings),
            max_queued: None,
        });
    }

    /// Where the surface offers copies out of its images.
    fn copyable(&self, presenter: &Presenter) -> bool {
        presenter.capabilities().is_ok_and(|c| {
            vk::ImageUsageFlags::from_raw(c.supported_usage_flags)
                .contains(vk::ImageUsageFlags::TRANSFER_SRC)
        })
    }

    fn surface_info(&self) -> &SurfaceInfo {
        &self.surface
    }

    fn current(&self, presenter: &Presenter) -> Option<ActiveOutput> {
        let (_, format, output, _) = presenter.current()?;
        Some(ActiveOutput {
            format: majestix_vk::format::to_desc(format)?,
            output,
            dynamic_hdr: presenter.dynamic_hdr(),
        })
    }

    fn present_mode(&self, presenter: &Presenter) -> Option<PresentMode> {
        presenter.current().map(|(_, _, _, mode)| from_vulkan(mode))
    }

    fn dynamic_hdr_error<'p>(&self, presenter: &'p Presenter) -> Option<&'p str> {
        presenter.dynamic_hdr_error()
    }

    fn set_pattern(&mut self, pattern: Option<HdrPattern>) {
        self.pass.pattern = pattern;
    }

    fn requery(&mut self, presenter: &mut Presenter) {
        self.surface.offered = surface_formats(presenter);
        presenter.invalidate();
    }

    fn set_settings(
        &mut self,
        settings: OutputSettings,
        presenter: Option<&mut Presenter>,
        pacing: Pacing,
    ) {
        let old = &self.pass.settings;
        if settings == *old {
            return;
        }
        let outputs_changed =
            settings.wishes != old.wishes || dynamic_hdr(&settings) != dynamic_hdr(old);
        self.pass.settings = settings;
        if let Some(presenter) = presenter {
            if outputs_changed {
                self.configure(presenter, pacing);
            }
            presenter.set_hdr_metadata(self.pass.settings.metadata);
        }
    }

    fn begin_frame(&mut self, frame: &majestix_vk::Frame<'_>, presenter: &mut Presenter) {
        #[cfg(feature = "hdr")]
        self.read_hdr10_plus(frame, presenter);
        #[cfg(not(feature = "hdr"))]
        let _ = (frame, presenter);
    }

    /// The pass for anything but the scene's own format as SDR.
    fn rebuild(
        &mut self,
        presenter: &Presenter,
        scene: Format,
    ) -> anyhow::Result<Option<Layers<Vulkan>>> {
        self.release();
        let Some((extent, format, output, _)) = presenter.current() else {
            return Ok(None);
        };
        let scene = majestix_vk::format::from_desc(scene);
        if format == scene && matches!(output, Output::Sdr(_)) {
            return Ok(None);
        }
        let cache = self.pass.device().pipeline_cache();
        self.pass.build(scene, presenter, cache)?;
        let Some(targets) = &self.pass.targets else {
            return Ok(None);
        };
        #[cfg(feature = "hdr")]
        if let Some(stats) = &mut self.stats {
            stats.bind(targets.scene_view)?;
        }
        melon_base::info!("renderer: output {output:?} in {format:?}, through the output pass");
        if self.pass.settings.metadata.is_some()
            && !matches!(
                output,
                Output::Hdr10(_) | Output::ScRgb | Output::Bt2020Linear
            )
        {
            melon_base::warn!(
                "renderer: HDR metadata asked for, but the swapchain fell back to {output:?}"
            );
        }
        self.images = presenter.images().to_vec();
        self.extent = extent;
        Ok(Some(Layers {
            scene: borrowed(targets.scene, targets.scene_view)?,
            ui: borrowed(targets.ui, targets.ui_view)?,
        }))
    }

    fn release(&mut self) {
        self.pass.release_targets();
        #[cfg(feature = "hdr")]
        if let Some(stats) = &mut self.stats {
            stats.unbind();
        }
        self.images.clear();
    }

    fn record(
        &mut self,
        rec: &mut majestix_vk::Recording<'_>,
        frame: &majestix_vk::Frame<'_>,
        index: usize,
    ) {
        let Some(&image) = self.images.get(index) else {
            return;
        };
        let last = vk::ImageLayout::PRESENT_SRC_KHR;
        self.pass.record(rec, (index, image), self.extent, last);
        #[cfg(feature = "hdr")]
        if dynamic_tone(&self.pass.settings)
            && let (Some(stats), Some(targets)) = (&self.stats, &self.pass.targets)
        {
            use miraculix::cast::Cast;
            let paper_white = self.pass.settings.paper_white.nearest_as::<f32>();
            stats.record(rec, frame, targets.scene, self.extent, paper_white);
        }
        #[cfg(not(feature = "hdr"))]
        let _ = frame;
    }

    /// Full HDR's SDR image.
    fn screenshot(&self) -> Option<(Texture, Format)> {
        let &(image, view, _) = self.pass.targets.as_ref()?.sdr.as_ref()?;
        let format = majestix_vk::format::to_desc(pass::SDR_FORMAT)?;
        Some((Texture::borrowed(image, view)?, format))
    }

    fn record_shots(&mut self, rec: &mut majestix_vk::Recording<'_>) -> Option<Self::Shot> {
        #[cfg(feature = "hdr")]
        let shot = self
            .pass
            .record_hdr_shot(rec, self.extent)
            .unwrap_or_else(|e| {
                melon_base::warn!("renderer: no HDR screenshot: {e:#}");
                None
            });
        #[cfg(not(feature = "hdr"))]
        let shot = None;
        if !self.pass.record_sdr(rec, self.extent) {
            self.pass.record_merge(rec, self.extent);
        }
        shot
    }

    fn destroy(&mut self) {
        self.release();
        self.pass.destroy();
        // Its ring retires its buffer when dropped, before the frames go.
        #[cfg(feature = "hdr")]
        if let Some(mut stats) = self.stats.take() {
            stats.destroy();
        }
    }
}

/// Melon's present mode as Vulkan's.
const fn to_vulkan(mode: PresentMode) -> VkPresentMode {
    match mode {
        PresentMode::Immediate => VkPresentMode::Immediate,
        PresentMode::Mailbox => VkPresentMode::Mailbox,
        PresentMode::Fifo => VkPresentMode::Fifo,
        PresentMode::FifoRelaxed => VkPresentMode::FifoRelaxed,
        PresentMode::FifoLatestReady => VkPresentMode::FifoLatestReady,
    }
}

/// Vulkan's present mode as Melon's.
const fn from_vulkan(mode: VkPresentMode) -> PresentMode {
    match mode {
        VkPresentMode::Immediate => PresentMode::Immediate,
        VkPresentMode::Mailbox => PresentMode::Mailbox,
        VkPresentMode::Fifo => PresentMode::Fifo,
        VkPresentMode::FifoRelaxed => PresentMode::FifoRelaxed,
        VkPresentMode::FifoLatestReady => PresentMode::FifoLatestReady,
    }
}

#[cfg(feature = "hdr")]
impl melon_render::output::Shot<Vulkan> for HdrShot {
    fn texture(&self) -> Option<Texture> {
        Texture::borrowed(self.image, self.view)
    }

    fn capture(self, scrgb: Vec<u8>, extent: Extent) -> melon_render::HdrCapture {
        melon_render::HdrCapture {
            width: extent.width,
            height: extent.height,
            scrgb,
            paper_white: self.paper_white,
            mastering: self.mastering,
        }
    }
}
