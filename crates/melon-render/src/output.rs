//! What stands between the frame and the window: how the presenter shows
//! its images and, where the platform has one, an output pass the frame
//! draws in front of (Vulkan's HDR output). Without one the frame draws
//! straight into the window's images, as SDR.

use crate::frame::capture::HdrCapture;
use crate::hdr::output::{ActiveOutput, HdrPattern, OutputSettings, SurfaceInfo};
use crate::Renderer;
use majestix_core::backend::{Backend, Presenter as _};
use majestix_core::desc::{Extent, Format};

/// How the presenter hands frames to the window, by Vulkan's present modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PresentMode {
    /// No wait for vertical blank: tears.
    Immediate,
    /// The newest frame at vertical blank, older ones dropped; no wait.
    Mailbox,
    /// A queue shown one per vertical blank.
    Fifo,
    /// FIFO, but a late frame is shown at once (and may tear).
    FifoRelaxed,
    /// FIFO, but at vertical blank the newest ready frame is shown and the
    /// older ones in the queue dropped.
    FifoLatestReady,
}

impl PresentMode {
    /// The mode's name, for F3: `fifo`, `mailbox`, `immediate`, ...
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Immediate => "immediate",
            Self::Mailbox => "mailbox",
            Self::Fifo => "fifo",
            Self::FifoRelaxed => "fifo_relaxed",
            Self::FifoLatestReady => "fifo_latest_ready",
        }
    }
}

/// Its [`PresentMode::name`], for log lines.
impl std::fmt::Display for PresentMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// How the presenter shows images.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacing {
    /// `Options.enableVsync`.
    pub vsync: bool,
    /// A present mode asked for by name, overriding `vsync` when offered.
    pub requested: Option<PresentMode>,
}

/// What the frame draws into in front of an output pass, sized with the
/// swapchain.
pub struct Layers<B: Backend> {
    /// The scene, in the scene's format.
    pub scene: B::Texture,
    /// The UI after the last call that reads the scene, premultiplied, in
    /// the scene's format.
    pub ui: B::Texture,
}

/// An image an output coded for an HDR screenshot, while its frame runs;
/// dropping it retires it.
pub trait Shot<B: Backend> {
    /// The image: scRGB half floats, the frame's size.
    fn texture(&self) -> Option<B::Texture>;

    /// The screenshot, `scrgb` the image's bytes read back at `extent`.
    fn capture(self, scrgb: Vec<u8>, extent: Extent) -> HdrCapture;
}

/// No HDR screenshot.
impl<B: Backend> Shot<B> for std::convert::Infallible {
    fn texture(&self) -> Option<B::Texture> {
        match *self {}
    }

    fn capture(self, _: Vec<u8>, _: Extent) -> HdrCapture {
        match self {}
    }
}

/// What the surface tells without an HDR output.
static PLAIN: SurfaceInfo = SurfaceInfo {
    color_spaces: false,
    hdr_metadata: false,
    offered: Vec::new(),
    local_dimming: None,
    hdr_scene: false,
};

/// The platform's way from the frame to the window. What it provides is
/// plain SDR: no output pass, nothing to report.
pub trait Output<B: Backend> {
    /// An HDR screenshot's image while its frame runs.
    type Shot: Shot<B>;

    /// Makes the presenter's next swapchains with `pacing` and the output's
    /// own wishes.
    fn configure(&self, presenter: &mut B::Presenter, pacing: Pacing);

    /// What the surface and device offered when last asked.
    fn surface_info(&self) -> &SurfaceInfo {
        &PLAIN
    }

    /// Whether `presenter`'s images can be copied from (screenshots, the
    /// blur), known before its first swapchain.
    fn copyable(&self, _presenter: &B::Presenter) -> bool {
        true
    }

    /// `presenter`'s format and output now.
    fn current(&self, _presenter: &B::Presenter) -> Option<ActiveOutput> {
        None
    }

    /// What `presenter`'s swapchain presents with; `None` where it doesn't
    /// say.
    fn present_mode(&self, _presenter: &B::Presenter) -> Option<PresentMode> {
        None
    }

    /// Why HDR10+ doesn't reach the display though asked to.
    fn dynamic_hdr_error<'p>(&self, _presenter: &'p B::Presenter) -> Option<&'p str> {
        None
    }

    /// The calibration screen's test pattern in place of the scene, or none.
    fn set_pattern(&mut self, _pattern: Option<HdrPattern>) {}

    /// Asks the surface again; the next acquire makes a new swapchain.
    fn requery(&mut self, presenter: &mut B::Presenter) {
        presenter.invalidate();
    }

    /// What the output is asked to do; `presenter`'s next swapchains, paced
    /// by `pacing`, are made for it.
    fn set_settings(
        &mut self,
        _settings: OutputSettings,
        _presenter: Option<&mut B::Presenter>,
        _pacing: Pacing,
    ) {
    }

    /// Once the frame's slot is free, before its image is acquired.
    fn begin_frame(&mut self, _frame: &B::Frame<'_>, _presenter: &mut B::Presenter) {}

    /// For `presenter`'s new swapchain, the scene drawn in `scene`: the
    /// layers the frame draws into in front of the output pass, or `None`
    /// to draw straight into the window's images.
    ///
    /// # Errors
    ///
    /// When the pass or its images can't be made.
    fn rebuild(
        &mut self,
        _presenter: &B::Presenter,
        _scene: Format,
    ) -> anyhow::Result<Option<Layers<B>>> {
        Ok(None)
    }

    /// Gives up what is sized with the swapchain.
    fn release(&mut self) {}

    /// Codes the layers (colour targets) into the window's image `index`,
    /// which is left to be shown; the layers are left sampled.
    fn record(&mut self, _rec: &mut B::Recording<'_>, _frame: &B::Frame<'_>, _index: usize) {}

    /// What a screenshot copies in place of the scene layer, and its format.
    fn screenshot(&self) -> Option<(B::Texture, Format)> {
        None
    }

    /// After [`record`](Self::record), for a screenshot: the frame as the
    /// display gets it, for an HDR output; and the scene layer, or
    /// [`screenshot`](Self::screenshot)'s image, readied as a colour target
    /// to be copied.
    fn record_shots(&mut self, _rec: &mut B::Recording<'_>) -> Option<Self::Shot> {
        None
    }

    /// Gives up everything; the device was waited idle.
    fn destroy(&mut self) {}
}

/// The output of `P`'s HDR screenshots.
pub(crate) type ShotOf<P> = <<P as crate::Platform>::Output as Output<
    <P as crate::Platform>::B,
>>::Shot;

impl<P: crate::Platform> Renderer<P> {
    /// What the surface and device offered when last asked.
    #[must_use]
    pub fn surface_info(&self) -> &SurfaceInfo {
        self.output.surface_info()
    }

    /// The swapchain's format and output now.
    #[must_use]
    pub fn current_output(&self) -> Option<ActiveOutput> {
        self.output.current(self.presenter.as_ref()?)
    }

    /// Why HDR10+ doesn't go through DXGI though asked to.
    #[must_use]
    pub fn dynamic_hdr_error(&self) -> Option<&str> {
        self.output.dynamic_hdr_error(self.presenter.as_ref()?)
    }

    /// The calibration screen's test pattern in place of the scene, or none.
    pub fn set_hdr_pattern(&mut self, pattern: Option<HdrPattern>) {
        self.output.set_pattern(pattern);
    }

    /// Asks the surface again and makes a new swapchain: the HDR screen's
    /// re-query, after the OS or compositor changed.
    pub fn requery_surface(&mut self) {
        if let Some(presenter) = &mut self.presenter {
            self.output.requery(presenter);
        }
    }

    /// The HDR output: what to ask the presenter for, and how the output
    /// pass codes it. A new swapchain follows when the outputs change.
    pub fn set_output(&mut self, settings: OutputSettings) {
        let pacing = self.swapchain.pacing();
        self.output
            .set_settings(settings, self.presenter.as_mut(), pacing);
    }
}
