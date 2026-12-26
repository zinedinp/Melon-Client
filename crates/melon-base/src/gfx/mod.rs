//! Graphics: the 2D renderer, and the parts the client's renderer is built
//! from. What every API shares lives here; each API's own parts in its
//! module, behind its feature:
//!
//! - [`quad`], [`ascii8`]: the quads a 2D frame is made of, and the font.
//! - [`gui_blocks`]: the uniform blocks vanilla's GUI shaders read.
//! - [`renderer2d`]: the 2D renderer, on whichever API the build has.
//! - [`ui`], [`texture`], [`pipeline`], [`uploads`]: what the 2D renderer
//!   and the client's are both built from, on any backend.
//! - [`pressure`]: GPU memory ran short, so the renderer gives some back.
//! - [`vulkan`] (feature `vulkan`): instance and device, and what the
//!   client's Vulkan renderer still makes by hand.
//! - [`opengl`] (feature `opengl`): the GL context through glutin.
//! - `directx` (features `directx12` and `directx11`, on Windows): the
//!   adapter through DXGI and the device of that version.

pub mod ascii8;
#[cfg(all(windows, any(feature = "directx11", feature = "directx12")))]
pub mod directx;
pub mod gui_blocks;
#[cfg(feature = "opengl")]
pub mod opengl;
#[cfg(feature = "gfx")]
pub mod pipeline;
#[cfg(feature = "gfx")]
pub mod pressure;
pub mod quad;
#[cfg(any(
    feature = "vulkan",
    feature = "opengl",
    all(windows, any(feature = "directx11", feature = "directx12"))
))]
pub mod renderer2d;
pub mod switches;
#[cfg(feature = "gfx")]
pub mod texture;
#[cfg(feature = "gfx")]
pub mod texture_update;
#[cfg(feature = "gfx")]
pub mod ui;
#[cfg(feature = "gfx")]
pub mod uploads;
#[cfg(feature = "vulkan")]
pub mod vulkan;

#[cfg(any(
    feature = "vulkan",
    feature = "opengl",
    all(windows, any(feature = "directx11", feature = "directx12"))
))]
pub use renderer2d::{Api, Renderer2d};

/// `size`, the window's inner size, as its swapchain takes it: in fullscreen
/// no bigger than the monitor's mode. With a fractional scale winit rounds
/// the logical size back up a pixel (KDE at 1.7: 2160.7 lines, so 2161 on a
/// 2160-line monitor), and a buffer bigger than the output keeps the
/// compositor from showing it directly (scanout, tearing): it scales each frame.
#[must_use]
pub fn drawable_size(
    window: &winit::window::Window,
    size: winit::dpi::PhysicalSize<u32>,
) -> winit::dpi::PhysicalSize<u32> {
    if window.fullscreen().is_none() {
        return size;
    }
    window.current_monitor().map_or(size, |monitor| {
        let mode = monitor.size();
        winit::dpi::PhysicalSize::new(size.width.min(mode.width), size.height.min(mode.height))
    })
}

/// Handle to a 2D texture (UI sprites, font pages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureId(pub usize);

/// What the F3 overlay's system-specs group needs about the GPU.
#[derive(Clone)]
pub struct DeviceInfo {
    /// `deviceName`, e.g. "AMD Radeon RX 7900 XTX (RADV NAVI31)".
    pub name: String,
    /// `DeviceInfo.type` as vanilla's suffix already applied.
    pub type_suffix: &'static str,
    /// `vendorName`.
    pub vendor: String,
    /// `backendName` plus `driverInfo`.
    pub backend: String,
    /// The driver's version, unpacked as its vendor packs it.
    pub driver: String,
    /// The driver's own name and version (Vulkan 1.2 `driverName` and `driverInfo`), e.g.
    /// "NVIDIA 560.94" or "radv Mesa 24.2.4"; empty on 1.0 and on 1.1 drivers without
    /// `VK_KHR_driver_properties`.
    pub driver_detail: String,
    /// Vendor and architecture, for what differs between them.
    pub gpu: numerobis::pci::Gpu,
}
