//! What the HDR screens show, kept with or without them: the screen
//! context carries it.

use melon_base::display::DisplayInfo;
use melon_render::hdr::output::{ActiveOutput, SurfaceInfo};

/// What the HDR screens show: read at start and on a re-query, the output
/// copied from the swapchain each frame.
#[derive(Debug, Clone, Default)]
pub struct HdrStatus {
    pub display: DisplayInfo,
    pub surface: SurfaceInfo,
    /// The swapchain's format and output now.
    pub output: Option<ActiveOutput>,
    /// Why HDR10+ doesn't go through DXGI though asked to.
    pub dynamic_hdr_error: Option<String>,
}
