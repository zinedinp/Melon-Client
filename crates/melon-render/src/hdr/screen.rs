//! The way to the window for an API with an HDR output: the output pass
//! while the swapchain isn't the scene's SDR, full HDR's frame statistics
//! for HDR10+, and the presenter's own part, a [`Screen`].

use super::output::{ActiveOutput, HdrPattern, Output, OutputSettings, SurfaceInfo, ToneCurve};
use super::pass::{self, OutputPass};
use crate::Platform;
use crate::output::{Layers, Pacing, PresentMode};
use crate::platform::Started;
use majestix_core::backend::{Backend, Presenter as _};
use majestix_core::desc::{Access, Format};
use numerobis::vulkan::color_space::ColorSpace;

/// What an API's presenter does for the HDR output beyond majestix-core's.
pub trait Screen<B: Backend> {
    /// Makes `presenter`'s next swapchains with `pacing` for the first of
    /// `wishes` the display takes; `dynamic`: HDR10+'s metadata goes to it.
    fn configure(
        &self,
        presenter: &mut B::Presenter,
        pacing: Pacing,
        wishes: &[Output],
        dynamic: bool,
    );

    /// `presenter`'s format and output now.
    fn current(&self, presenter: &B::Presenter) -> Option<ActiveOutput>;

    /// What `presenter`'s swapchain presents with.
    fn present_mode(&self, presenter: &B::Presenter) -> Option<PresentMode>;

    /// Whether `presenter`'s images can be copied from.
    fn copyable(&self, _presenter: &B::Presenter) -> bool {
        true
    }

    /// The formats and colour spaces the display takes now.
    fn offered(&self, presenter: &B::Presenter) -> Vec<(Option<Format>, Option<ColorSpace>)>;

    /// Tells the display how the frames were mastered, or nothing more.
    fn set_hdr_metadata(
        &mut self,
        presenter: &mut B::Presenter,
        metadata: Option<keinbonus::hdr::formats::Hdr10>,
    );

    /// HDR10+'s metadata (an ITU-T T.35 payload) for the next frame shown;
    /// whether it reaches the display.
    fn set_hdr10_plus(&mut self, presenter: &mut B::Presenter, payload: &[u8]) -> bool;

    /// Why HDR10+ doesn't reach the display though asked to.
    fn dynamic_hdr_error<'a>(&'a self, _presenter: &'a B::Presenter) -> Option<&'a str> {
        None
    }

    /// Once per frame, before its image is acquired.
    fn begin_frame(&self) {}
}

/// The HDR output and what it knows of the display.
pub struct HdrOutput<B: Backend, S> {
    screen: S,
    pass: OutputPass<B>,
    /// Full HDR's frame statistics for the HDR10+ curve.
    #[cfg(feature = "hdr")]
    stats: Option<super::stats::HdrStats<B>>,
    surface: SurfaceInfo,
}

impl<B: Backend, S: Screen<B>> HdrOutput<B, S> {
    /// The output through `screen` for what `started` brought up, on a
    /// surface that is like `surface`, its offers asked here.
    ///
    /// # Errors
    ///
    /// Out of memory, or a shader the driver refuses.
    pub fn new<P: Platform<B = B>>(
        started: &Started<P>,
        screen: S,
        mut surface: SurfaceInfo,
    ) -> anyhow::Result<Self> {
        surface.offered = screen.offered(&started.presenter);
        Ok(Self {
            pass: OutputPass::new(&started.device, P::shader)?,
            #[cfg(feature = "hdr")]
            stats: surface
                .hdr_scene
                .then(|| super::stats::HdrStats::new(&started.device, &started.frames, P::shader))
                .transpose()?,
            surface,
            screen,
        })
    }

    /// The HDR10+ curve from what this slot's last frame counted.
    #[cfg(feature = "hdr")]
    fn read_hdr10_plus(&mut self, frame: &B::Frame<'_>, presenter: &mut B::Presenter) {
        let settings = &self.pass.settings;
        if dynamic_tone(settings)
            && let Some(stats) = &mut self.stats
            && let Some(mut curve) = stats.read(frame, settings.peak)
        {
            // HDR10+'s first application version, as its displays take it.
            curve.application_version = 1;
            let to_display =
                dynamic_hdr(settings) && self.screen.set_hdr10_plus(presenter, &curve.to_t35());
            self.pass.dynamic = (!to_display).then_some(curve);
        }
    }
}

/// HDR10+'s metadata goes to the display.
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

impl<B: Backend, S: Screen<B>> crate::output::Output<B> for HdrOutput<B, S> {
    #[cfg(feature = "hdr")]
    type Shot = pass::HdrShot<B>;
    #[cfg(not(feature = "hdr"))]
    type Shot = std::convert::Infallible;

    fn configure(&self, presenter: &mut B::Presenter, pacing: Pacing) {
        let settings = &self.pass.settings;
        self.screen
            .configure(presenter, pacing, &settings.wishes, dynamic_hdr(settings));
    }

    fn copyable(&self, presenter: &B::Presenter) -> bool {
        self.screen.copyable(presenter)
    }

    fn surface_info(&self) -> &SurfaceInfo {
        &self.surface
    }

    fn current(&self, presenter: &B::Presenter) -> Option<ActiveOutput> {
        self.screen.current(presenter)
    }

    fn present_mode(&self, presenter: &B::Presenter) -> Option<PresentMode> {
        self.screen.present_mode(presenter)
    }

    fn dynamic_hdr_error<'a>(&'a self, presenter: &'a B::Presenter) -> Option<&'a str> {
        self.screen.dynamic_hdr_error(presenter)
    }

    fn set_pattern(&mut self, pattern: Option<HdrPattern>) {
        self.pass.pattern = pattern;
    }

    fn requery(&mut self, presenter: &mut B::Presenter) {
        self.surface.offered = self.screen.offered(presenter);
        presenter.invalidate();
    }

    fn set_settings(
        &mut self,
        settings: OutputSettings,
        presenter: Option<&mut B::Presenter>,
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
            self.screen
                .set_hdr_metadata(presenter, self.pass.settings.metadata);
        }
    }

    fn begin_frame(&mut self, frame: &B::Frame<'_>, presenter: &mut B::Presenter) {
        self.screen.begin_frame();
        #[cfg(feature = "hdr")]
        self.read_hdr10_plus(frame, presenter);
        #[cfg(not(feature = "hdr"))]
        let _ = (frame, presenter);
    }

    /// The pass for anything but the scene's own format as SDR.
    fn rebuild(
        &mut self,
        presenter: &B::Presenter,
        scene: Format,
    ) -> anyhow::Result<Option<Layers<B>>> {
        use majestix_core::backend::Texture as _;
        self.release();
        let images = presenter.textures();
        let (Some(now), Some(first)) = (self.current(presenter), images.first()) else {
            return Ok(None);
        };
        let ActiveOutput { format, output, .. } = now;
        if format == scene && matches!(output, Output::Sdr(_)) {
            return Ok(None);
        }
        self.pass.ensure_pipeline(format, output)?;
        self.pass.make_targets(scene, first.extent(), &images)?;
        let Some((scene, ui)) = self.pass.layers() else {
            return Ok(None);
        };
        #[cfg(feature = "hdr")]
        if let Some(stats) = &mut self.stats {
            stats.bind(scene)?;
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
        Ok(Some(Layers { scene, ui }))
    }

    fn release(&mut self) {
        self.pass.release_targets();
        #[cfg(feature = "hdr")]
        if let Some(stats) = &mut self.stats {
            stats.unbind();
        }
    }

    fn record(&mut self, rec: &mut B::Recording<'_>, frame: &B::Frame<'_>, index: usize) {
        self.pass.record(rec, index, Access::PRESENT);
        #[cfg(feature = "hdr")]
        if dynamic_tone(&self.pass.settings)
            && let (Some(stats), Some((scene, _))) = (&mut self.stats, self.pass.layers())
        {
            use miraculix::cast::Cast;
            let paper_white = self.pass.settings.paper_white.nearest_as::<f32>();
            stats.record(rec, frame, scene, paper_white);
        }
        #[cfg(not(feature = "hdr"))]
        let _ = frame;
    }

    /// Full HDR's SDR image.
    fn screenshot(&self) -> Option<(B::Texture, Format)> {
        Some((self.pass.sdr_image()?, pass::SDR_FORMAT))
    }

    fn record_shots(&mut self, rec: &mut B::Recording<'_>) -> Option<Self::Shot> {
        #[cfg(feature = "hdr")]
        let shot = self.pass.record_hdr_shot(rec).unwrap_or_else(|e| {
            melon_base::warn!("renderer: no HDR screenshot: {e:#}");
            None
        });
        #[cfg(not(feature = "hdr"))]
        let shot = None;
        if !self.pass.record_sdr(rec) {
            self.pass.record_merge(rec);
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
