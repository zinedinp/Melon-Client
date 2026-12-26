//! The Melon renderer on Vulkan: [`VulkanPlatform`] brings the device up
//! (numerobis decides, majestix-vk calls) and hands it to
//! [`melon_render::Renderer`].
//!
//! What only Vulkan has lives here: its part of the HDR output
//! ([`HdrOutput`]), the timestamp and pipeline statistics queries
//! ([`GpuTimer`]), the pipeline cache and the SPIR-V build.

mod cache;
mod hdr;
mod residency;
mod spirv;
mod timer;

use ash::vk;
use majestix_core::desc::Memory;
use melon_assets::assets::shaders;
use melon_base::gfx::texture_update::PendingInit;
use melon_base::gfx::vulkan::{device, features, find_depth_format, instance, texture_update};
use melon_render::platform::{Limits, Started};
use melon_render::post::shader::{PackShader, PackSource};
use melon_render::{MAX_FRAMES_IN_FLIGHT, Platform};
use miraculix::cast::Cast;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

pub use hdr::{HdrOutput, VulkanScreen};
pub use timer::GpuTimer;

/// Vulkan, for [`melon_render::Renderer`].
pub enum VulkanPlatform {}

/// The first word of SPIR-V.
const SPIRV_MAGIC: u32 = 0x0723_0203;

/// The renderer on Vulkan.
pub type Renderer = melon_render::Renderer<VulkanPlatform>;

/// What Vulkan keeps beside the renderer.
pub struct VulkanKept {
    /// Uploads at once go on it.
    queue: majestix_vk::Queue,
    /// The instance lists HDR colour spaces.
    color_spaces: bool,
    /// What the pipelines are built with, saved on close.
    cache: Option<cache::PipelineCache>,
}

impl Platform for VulkanPlatform {
    type B = majestix_vk::Vulkan;
    type Output = HdrOutput;
    type Timer = GpuTimer;
    type Kept = VulkanKept;
    /// The HDR output pass codes it for the window.
    const HDR_SCENE: bool = true;

    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<Started<Self>> {
        residency::warm_up();
        let display = window.display_handle()?.as_raw();
        let instance = instance::create(Some(display), validation)?;
        // SAFETY: the window outlives the renderer, which the device (that
        // keeps the surface alive) is dropped with.
        let surface = unsafe { instance.surface(display, window.window_handle()?.as_raw()) }?;
        let gpu = device::pick(&instance, Some(&surface), features::GAME)?;
        let (layer, queue) = device::create(&instance, &gpu)?;
        let cache = cache::PipelineCache::open(&layer);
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
        let limits = gpu.gpu.limits();
        let timer = GpuTimer::new(
            &layer,
            &limits,
            gpu.timestamp_bits,
            MAX_FRAMES_IN_FLIGHT,
            gpu.features.statistics(),
        );
        Ok(Started {
            depth_format: find_depth_format(&layer)?,
            surface_format: presenter
                .surface_format(numerobis::vulkan::swapchain::Encoding::Unorm)?
                .ok_or_else(|| {
                    anyhow::anyhow!("the surface offers no format majestix-core names")
                })?,
            limits: Limits {
                max_texture_side: limits.max_texture_side,
                max_stage_samplers: limits.max_stage_samplers,
                max_color_attachments: limits.max_color_attachments,
                independent_blend: gpu.features.independent_blend(),
            },
            info: gpu.info,
            device: layer,
            frames,
            presenter,
            mesh_memory,
            timer,
            kept: VulkanKept {
                queue,
                color_spaces: instance.color_spaces(),
                cache,
            },
        })
    }

    fn output(
        started: &mut Started<Self>,
        window: &winit::window::Window,
        hdr_scene: bool,
    ) -> anyhow::Result<HdrOutput> {
        // HDR10+ to the display goes through a DXGI swapchain on the window.
        #[cfg(all(windows, feature = "hdr"))]
        if let Ok(handle) = window.window_handle()
            && let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            // SAFETY: the surface's own window, which outlives the renderer.
            unsafe {
                started
                    .presenter
                    .set_dxgi_window(win32.hwnd.get(), &started.kept.queue);
            };
        }
        #[cfg(not(all(windows, feature = "hdr")))]
        let _ = window;
        let color_spaces = started.kept.color_spaces;
        let surface = hdr::surface(&started.presenter, color_spaces, hdr_scene);
        HdrOutput::new(started, VulkanScreen, surface)
    }

    fn upload_now(
        kept: &VulkanKept,
        device: &majestix_vk::Device,
        inits: &[PendingInit<majestix_vk::Vulkan>],
    ) -> anyhow::Result<()> {
        texture_update::submit_now(device, &kept.queue, inits)
    }

    fn shader(
        device: &majestix_vk::Device,
        shader: melon_render::shaders::Shader,
    ) -> &'static majestix_vk::Spirv<'static> {
        spirv::code(device, shader)
    }

    /// The pack's SPIR-V as it is.
    fn pack_shader(words: &[u32]) -> anyhow::Result<Box<majestix_vk::Spirv<'static>>> {
        anyhow::ensure!(words.first() == Some(&SPIRV_MAGIC), "no SPIR-V");
        // SAFETY: shaderc's output for Vulkan 1.0 (`melon_shaderpack::compile`),
        // or the cache's copy of it, checked against its hash when read.
        Ok(Box::new(unsafe {
            majestix_vk::Spirv::from_vec(words.to_vec())
        }))
    }

    /// shaderc's SPIR-V, its bindings renumbered for the pipeline.
    fn pack_source(src: &PackSource<'_>) -> anyhow::Result<PackShader<majestix_vk::Vulkan>> {
        let words = shaders::compile(
            src.assets_root,
            src.name,
            src.stage,
            src.source,
            src.defines,
            src.interface,
        )?;
        let inputs = shaders::input_locations(&words);
        // SAFETY: shaderc's output for Vulkan 1.0, its bindings and locations
        // renumbered by `shaders::rebind` and nothing else changed.
        let code = Box::new(unsafe { majestix_vk::Spirv::from_vec(words) });
        Ok(PackShader { code, inputs })
    }

    /// `None` without `VK_EXT_memory_budget`.
    fn vram(device: &majestix_vk::Device) -> Option<(u64, u64)> {
        let heaps = device.heaps();
        let vram = heaps
            .iter()
            .filter(|h| h.device_local)
            .max_by_key(|h| h.size)?;
        Some((vram.usage?, vram.budget?))
    }

    fn close(kept: &mut VulkanKept, device: &majestix_vk::Device) {
        if let Some(cache) = kept.cache.take() {
            cache.close(device);
        }
    }

    /// `VK_ERROR_DEVICE_LOST`, raw or through majestix-vk.
    fn device_lost(e: &anyhow::Error) -> bool {
        const LOST: vk::Result = vk::Result::ERROR_DEVICE_LOST;
        e.chain().any(|cause| {
            cause.downcast_ref::<vk::Result>() == Some(&LOST)
                || matches!(
                    cause.downcast_ref::<majestix_vk::Error>(),
                    Some(majestix_vk::Error::Vulkan(LOST))
                )
        })
    }

    /// Device or host memory out, raw or through majestix-vk, or the
    /// allocation count at its limit.
    fn out_of_memory(e: &anyhow::Error) -> bool {
        const OUT: [vk::Result; 2] = [
            vk::Result::ERROR_OUT_OF_DEVICE_MEMORY,
            vk::Result::ERROR_OUT_OF_HOST_MEMORY,
        ];
        e.chain().any(|cause| {
            cause
                .downcast_ref::<vk::Result>()
                .is_some_and(|r| OUT.contains(r))
                || match cause.downcast_ref::<majestix_vk::Error>() {
                    Some(majestix_vk::Error::Vulkan(r)) => OUT.contains(r),
                    Some(majestix_vk::Error::AllocationLimit) => true,
                    _ => false,
                }
        })
    }
}
