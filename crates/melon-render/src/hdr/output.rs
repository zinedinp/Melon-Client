//! What the HDR output is asked to do, and what it reports of the surface
//! and the swapchain: what the instance and device can do, what the
//! surface offers (read at start and on a re-query, not per frame), and
//! what the swapchain uses now.

use majestix_core::desc::Format;
use numerobis::vulkan::color_space::ColorSpace;
pub use numerobis::vulkan::swapchain::{Output, Precision};

/// Which of Vulkan's extensions for HDR are on.
#[derive(Debug, Clone, Copy)]
pub struct HdrExtensions {
    /// `VK_EXT_swapchain_colorspace`.
    pub color_spaces: bool,
    /// `VK_EXT_hdr_metadata`.
    pub hdr_metadata: bool,
}

/// What the platform's surface and device offer for HDR.
#[derive(Debug, Clone, Default)]
pub struct SurfaceInfo {
    /// Vulkan's extensions for HDR; `None` on the other APIs.
    pub extensions: Option<HdrExtensions>,
    /// The surface's formats, each with its colour space; `None` where
    /// majestix-core has no name for the format.
    pub offered: Vec<(Option<Format>, Option<ColorSpace>)>,
    /// AMD `FreeSync` 2 is on, and whether the display dims locally.
    pub local_dimming: Option<bool>,
    /// The scene is drawn in 16-bit float (full HDR, chosen at start).
    pub hdr_scene: bool,
}

impl SurfaceInfo {
    /// The colour spaces offered, each once, in the surface's order.
    #[must_use]
    pub fn color_spaces_offered(&self) -> Vec<ColorSpace> {
        let mut spaces = Vec::new();
        for &(_, space) in &self.offered {
            if let Some(space) = space
                && !spaces.contains(&space)
            {
                spaces.push(space);
            }
        }
        spaces
    }
}

/// The swapchain's format and colour space now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveOutput {
    pub format: Format,
    pub output: Output,
    /// Presented through DXGI, HDR10+ reaching the display.
    pub dynamic_hdr: bool,
}

impl ActiveOutput {
    /// The format's name.
    #[must_use]
    pub fn format_name(self) -> String {
        format!("{:?}", self.format)
    }

    /// Bits per colour of the format: 8, 10 or 16.
    #[must_use]
    pub fn bits(self) -> u32 {
        match self.format {
            Format::A2b10g10r10Unorm | Format::A2r10g10b10Unorm => 10,
            Format::Rgba16Sfloat => 16,
            _ => 8,
        }
    }

    /// The colour space's numerobis name.
    #[must_use]
    pub fn color_space_name(self) -> &'static str {
        self.output.color_space().name()
    }
}

/// What the HDR output is asked to do (Melon Settings' HDR group, with the
/// display's own values where they are "Auto").
#[derive(Debug, Clone, PartialEq)]
pub struct OutputSettings {
    /// The outputs to ask the presenter for, best first; SDR when none is offered.
    pub wishes: Vec<Output>,
    /// Where SDR white sits in HDR, cd/m².
    pub paper_white: f64,
    /// The display's peak, cd/m² (HLG's OOTF, `FreeSync` 2's range, the metadata).
    pub peak: f64,
    /// The UI's light against the paper white.
    pub ui_brightness: f64,
    /// Light HDR's highlight expansion: Method C's curve on luminance in
    /// cd/m² of its 100 cd/m² SDR, its linear part unchanged (`k1` 1).
    pub expansion: Option<keinbonus::hdr::itm::MethodC>,
    /// Full HDR's way to the display; `None` in light HDR.
    pub tone: Option<ToneCurve>,
    /// sRGB stretched to the display's primaries instead of kept exact.
    pub expanded: bool,
    /// The display's primaries, when it says them.
    pub display_primaries: Option<keinbonus::primaries::Chromaticities>,
    /// Static HDR metadata for the swapchain, `None` to send none.
    pub metadata: Option<keinbonus::hdr::formats::Hdr10>,
}

impl Default for OutputSettings {
    /// Vanilla's SDR.
    fn default() -> Self {
        Self {
            wishes: vec![Output::Sdr(numerobis::vulkan::swapchain::Encoding::Unorm)],
            paper_white: 203.0,
            peak: 1000.0,
            ui_brightness: 1.0,
            expansion: None,
            tone: None,
            expanded: false,
            display_primaries: None,
            metadata: None,
        }
    }
}

/// How full HDR's scene meets the display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToneCurve {
    /// BT.2390's roll-off from `source_peak` to the display's peak, cd/m².
    Bt2390 { source_peak: f64 },
    /// Nothing above this, cd/m².
    Clip(f64),
    /// HDR10+'s basic tone curve from each frame's light (`hdr_stats`),
    /// to the display's peak; BT.2390 until the first frames are counted.
    Hdr10Plus,
    /// HDR10+'s metadata to the display, which maps each frame itself:
    /// the scene clipped at `source_peak` cd/m². Melon applies the curve
    /// instead where the metadata can't go (no DXGI swapchain).
    Hdr10PlusDisplay { source_peak: f64 },
}

/// A test pattern in place of the scene (the HDR calibration screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HdrPattern {
    /// The signal's top around a square at the peak setting: the square
    /// is gone once the display clips there.
    Peak,
    /// A white field at the paper white above an SDR grey wedge.
    PaperWhite,
}

/// How far above the paper white full HDR's scene reaches: BT.2390's
/// source peak.
pub const SCENE_HEADROOM: f64 = 10.0;

impl OutputSettings {
    /// The SDR image of a full HDR frame, for a screenshot: clipped at the
    /// paper white as SDR clips at white, the UI as it is.
    #[must_use]
    pub fn sdr(&self) -> Self {
        Self {
            tone: Some(ToneCurve::Clip(self.paper_white)),
            expansion: None,
            ui_brightness: 1.0,
            expanded: false,
            ..self.clone()
        }
    }
}
