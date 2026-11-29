//! The HDR output: tone mapping and encoding into the swapchain, and the
//! scene's statistics for dynamic metadata.

pub mod output;
#[cfg(feature = "hdr")]
pub(crate) mod stats;

/// The HDR output and what it knows of the display.
pub(crate) struct Hdr {
    /// The Vulkan side of HDR, for the HDR screen.
    pub(crate) surface_info: output::SurfaceInfo,
    /// The HDR output pass, used while the swapchain isn't the scene's SDR.
    pub(crate) output: output::OutputPass,
    /// Full HDR's frame statistics for the HDR10+ curve.
    #[cfg(feature = "hdr")]
    pub(crate) stats: Option<stats::HdrStats>,
}
