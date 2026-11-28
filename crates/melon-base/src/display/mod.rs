//! The display the window is on, as majestix-vk's `present::display` reads
//! it: what the monitor, the OS and the compositor say about HDR.

pub use majestix_vk::present::display::*;

/// What the platform says about the display `window` is on; nothing
/// without the `hdr` feature, which asks the OS.
#[cfg(not(feature = "hdr"))]
#[must_use]
pub fn query(_window: &winit::window::Window) -> DisplayInfo {
    DisplayInfo::default()
}

/// What the platform says about the display `window` is on.
#[cfg(feature = "hdr")]
#[must_use]
pub fn query(window: &winit::window::Window) -> DisplayInfo {
    let monitor = window.current_monitor();
    #[cfg(windows)]
    let hmonitor = {
        use winit::platform::windows::MonitorHandleExtWindows as _;
        monitor
            .as_ref()
            .map(winit::monitor::MonitorHandle::hmonitor)
    };
    #[cfg(not(windows))]
    let hmonitor = None;
    majestix_vk::present::display::query(&MonitorId {
        hmonitor,
        name: monitor
            .as_ref()
            .and_then(winit::monitor::MonitorHandle::name),
    })
}
