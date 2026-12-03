//! The Melon renderer on Vulkan: [`VulkanPlatform`] brings the device up
//! (numerobis decides, majestix-vk calls) and hands it to
//! [`melon_render::Renderer`].
//!
//! What only Vulkan has moves here as the renderer turns universal: the
//! HDR output ([`HdrOutput`]); next the pipeline cache, pipeline
//! statistics, the SPIR-V build.

mod hdr;

use majestix_core::desc::Memory;
use melon_base::gfx::vulkan::{device, features, instance, residency};
use melon_render::{MAX_FRAMES_IN_FLIGHT, Platform, VulkanStarted};
use miraculix::cast::Cast;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

pub use hdr::HdrOutput;
#[cfg(feature = "hdr")]
pub use hdr::HdrShot;

/// Vulkan, for [`melon_render::Renderer`].
pub enum VulkanPlatform {}

/// The renderer on Vulkan.
pub type Renderer = melon_render::Renderer<VulkanPlatform>;

impl Platform for VulkanPlatform {
    type B = majestix_vk::Vulkan;
    type Started = VulkanStarted;
    type Output = HdrOutput;

    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<VulkanStarted> {
        residency::warm_up();
        let display = window.display_handle()?.as_raw();
        let instance = instance::create(Some(display), validation)?;
        // SAFETY: the window outlives the renderer, which the device (that
        // keeps the surface alive) is dropped with.
        let surface = unsafe { instance.surface(display, window.window_handle()?.as_raw()) }?;
        let gpu = device::pick(&instance, Some(&surface), features::GAME)?;
        let (layer, queue) = device::create(&instance, &gpu)?;
        let frames =
            majestix_vk::Frames::new(&layer, &queue, MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>())?;
        let mesh_memory = match residency::Residency::new(&layer, gpu.info.gpu).mesh_memory() {
            majestix_vk::MemoryUse::DeviceMapped => Memory::DeviceMapped,
            _ => Memory::Device,
        };
        // The config waits for the formats; there is no swapchain before the
        // first acquire.
        let presenter = majestix_vk::Presenter::on_surface(
            &layer,
            &instance,
            &surface,
            &frames,
            majestix_vk::PresentConfig::default(),
        )?;
        Ok(VulkanStarted {
            color_spaces: instance.color_spaces(),
            gpu,
            device: layer,
            queue,
            frames,
            presenter,
            mesh_memory,
        })
    }

    fn output(
        started: &mut VulkanStarted,
        window: &winit::window::Window,
        hdr_scene: bool,
    ) -> anyhow::Result<HdrOutput> {
        // HDR10+ to the display goes through a DXGI swapchain on the window.
        #[cfg(all(windows, feature = "hdr"))]
        if let Ok(handle) = window.window_handle()
            && let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            // SAFETY: the surface's own window, which outlives the renderer.
            unsafe { started.presenter.set_dxgi_window(win32.hwnd.get(), &started.queue) };
        }
        #[cfg(not(all(windows, feature = "hdr")))]
        let _ = window;
        HdrOutput::new(started, hdr_scene)
    }
}
