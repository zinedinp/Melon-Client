//! Bringing Vulkan up, one step each: instance, device, render passes and
//! pipelines, then the long-lived pools and buffers.

mod pipelines;

use melon_base::gfx::{device, features, instance, residency};
#[cfg(test)]
pub(super) use pipelines::create_render_passes;
pub(super) use pipelines::{RenderPasses, attachments};
mod resources;

use crate::SwapchainFlag;
use crate::{
    MAX_FRAMES_IN_FLIGHT, Renderer, choose_surface_format, find_depth_format, memory::mesh_arena,
    post::blur,
};
use ash::vk;
use image::RgbaImage;
use miraculix::cast::Cast;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

/// The scene's format in full HDR.
const HDR_SCENE_FORMAT: vk::Format = vk::Format::R16G16B16A16_SFLOAT;

impl Renderer {
    /// A renderer for `window`; `hdr_scene` draws the scene in 16-bit
    /// float for full HDR, every pipeline built for it (so only at start).
    ///
    /// # Errors
    ///
    /// When Vulkan can't be loaded, no device fits, or a resource can't be made.
    pub fn new(
        window: &winit::window::Window,
        enable_validation: bool,
        hdr_scene: bool,
    ) -> anyhow::Result<Self> {
        // SAFETY: the renderer makes every handle itself, so the module's rules start out true.
        unsafe { Self::new_inner(window, enable_validation, hdr_scene) }
    }

    pub(super) unsafe fn new_inner(
        window: &winit::window::Window,
        enable_validation: bool,
        hdr_scene: bool,
    ) -> anyhow::Result<Self> {
        use mesh_arena::{Kind, MeshArena};
        residency::warm_up();
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let entry = unsafe { melon_base::gfx::loader::load() }?;
        let display = window.display_handle()?.as_raw();
        let instance::Instance {
            instance,
            debug,
            labels,
            api,
            extensions,
            color_spaces,
            // SAFETY: `device` is live, and the infos name only its own live handles.
        } = unsafe { instance::create(&entry, display, enable_validation) }?;
        let (surface_loader, surface) =
            // SAFETY: `instance` is live, and the physical device and surface are its own.
            unsafe { instance::create_surface(&entry, &instance, display, window.window_handle()?.as_raw()) }?;

        // SAFETY: `device` is live, and the infos name only its own live handles.
        let gpu = unsafe { device::pick(&instance, api, &surface_loader, surface) }?;
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let features =
            unsafe { features::probe(&instance, gpu.physical, api, &extensions, features::GAME) };
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let (raw_device, _) = unsafe { device::create(&instance, &gpu, &features) }?;
        // SAFETY: made just now from `features.plan` on `gpu.physical`, with one
        // queue of `gpu.queue_family`; the layer is dropped before the instance.
        let layer = unsafe {
            majestix_vk::Device::adopt(
                &instance,
                gpu.physical,
                raw_device,
                features.plan.clone(),
                &[(gpu.queue_family, 1)],
            )
        }?;
        if labels {
            // SAFETY: the instance was made with `VK_EXT_debug_utils` on.
            unsafe { layer.enable_debug_utils() };
        }
        let pipeline_cache = crate::pipeline::cache::PipelineCache::open(&layer);
        let queue = layer.queue(gpu.queue_family, 0)?;
        let ring =
            majestix_vk::Frames::new(&layer, &queue, MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>())?;
        let mesh_memory = residency::Residency::new(&layer, gpu.info.gpu).mesh_memory();

        // The config waits for the formats; there is no swapchain before the
        // first acquire.
        // SAFETY: `surface` is the instance's, outlives the presenter (dropped
        // first in `Drop`), and `device_pick` chose a family that presents to it.
        let mut presenter = unsafe {
            majestix_vk::Presenter::new(
                &layer,
                &entry,
                surface,
                &ring,
                majestix_vk::PresentConfig::default(),
            )
        }?;
        let depth_format = find_depth_format(&layer)?;
        let surface_format = choose_surface_format(&presenter)?.format;
        // Full HDR's scene: 16-bit float, which every device draws, blends and samples.
        let hdr_scene = cfg!(feature = "hdr") && hdr_scene && {
            let wanted = vk::FormatFeatureFlags::COLOR_ATTACHMENT
                | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND
                | vk::FormatFeatureFlags::SAMPLED_IMAGE
                | vk::FormatFeatureFlags::TRANSFER_SRC;
            layer
                .format_properties(HDR_SCENE_FORMAT)
                .optimal_tiling_features
                .contains(wanted)
        };
        let scene_format = if hdr_scene {
            melon_base::info!("renderer: full HDR, the scene in {HDR_SCENE_FORMAT:?}");
            HDR_SCENE_FORMAT
        } else {
            surface_format
        };
        let passes = pipelines::create_render_passes(&layer, scene_format, depth_format)?;
        let post = crate::post::gpu::Post::new(&layer, &queue, scene_format)?;
        let pictures = crate::pass::picture::Pictures::new(&layer, scene_format, depth_format)?;

        let globals = crate::memory::globals::GlobalBuffers::new(&layer, &ring)?;
        // The glint is white until a world's resources bind theirs.
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let gui_uniforms = crate::gui_uniforms::GuiUniforms::new(&layer, &queue, &ring, &white)?;
        let layouts =
            pipelines::create_set_layouts(&layer, globals.set_layout(), gui_uniforms.set_layout())?;
        let indirect = if features.multi_draw() {
            Some(crate::cull::indirect::DrawBuffers::new(
                &layer,
                MAX_FRAMES_IN_FLIGHT,
                layouts.world.draws,
            ))
        } else {
            None
        };
        // Level 0 of its pyramid is read from the depth buffer.
        let depth_readable = layer
            .format_properties(depth_format)
            .optimal_tiling_features
            .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE);
        // The culled draws are counted on the GPU.
        let occlusion = if features.draw_count()
            && layer.has_draw_indirect_count()
            && indirect.is_some()
            && depth_readable
            && crate::cull::occlusion::wanted()
        {
            Some(crate::cull::occlusion::Occlusion::new(
                &layer,
                MAX_FRAMES_IN_FLIGHT,
            )?)
        } else {
            None
        };
        let expand = if indirect.is_some() && crate::cull::expand::wanted() {
            Some(crate::cull::expand::Expand::new(&layer, &ring)?)
        } else {
            None
        };
        let pipelines = pipelines::create(
            &layer,
            &passes.clear,
            &post.color_pass,
            &layouts,
            features.multi_draw(),
        )?;

        let samplers = resources::create_samplers(&layer)?;
        let blur = blur::Blur::new(
            &layer,
            scene_format,
            &passes.clear,
            layouts.texture,
            samplers.linear,
            pipeline_cache
                .as_ref()
                .map(crate::pipeline::cache::PipelineCache::handle),
        )?;
        let frames = resources::create_frames();
        // Rewrites up to 1 MiB keep their buffer; none is under 64 KiB.
        let update_staging = majestix_vk::Staging::new(&layer, &ring, 1 << 20, 64 * 1024);
        let ui_vertices = crate::UiVertices::new(&layer, &queue, &ring)?;
        let sky_cube = resources::create_sky_cube(&layer, &queue)?;
        let meshes = MeshArena::new(&layer, &queue, &ring, Kind::Vertices, mesh_memory)?;
        let quad_meshes = MeshArena::new(&layer, &queue, &ring, Kind::Quads, mesh_memory)?;
        let particle_meshes = MeshArena::new(&layer, &queue, &ring, Kind::Instances, mesh_memory)?;
        let line_meshes = MeshArena::new(&layer, &queue, &ring, Kind::Instances, mesh_memory)?;
        let index_lists = MeshArena::new(&layer, &queue, &ring, Kind::Indices, mesh_memory)?;
        let translucent_quads = MeshArena::new(&layer, &queue, &ring, Kind::Quads, mesh_memory)?;
        let compact = (pipelines.translucent_compact.is_some() && indirect.is_some())
            .then(|| crate::memory::compact::Compact::new(&layer, layouts.world.compact));
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let quad_sets = crate::memory::quad_table::QuadSets::new(&layer, layouts.world.table);
        let gpu_timer = crate::query::gpu_timer::GpuTimer::new(
            &layer,
            &gpu.limits,
            gpu.timestamp_bits,
            MAX_FRAMES_IN_FLIGHT,
            features.statistics(),
        );
        let size = window.inner_size();
        let window_extent = vk::Extent2D {
            width: size.width.max(1),
            height: size.height.max(1),
        };
        // What the presenter will grant, known before its first swapchain:
        // the post chains are loaded before the first frame.
        let can_copy =
            vk::ImageUsageFlags::from_raw(presenter.capabilities()?.supported_usage_flags)
                .contains(vk::ImageUsageFlags::TRANSFER_SRC);
        let swapchain = resources::swapchain(window_extent, scene_format, depth_format, can_copy);
        presenter.set_config(swapchain.present_config());
        // HDR10+ to the display goes through a DXGI swapchain on the window.
        #[cfg(all(windows, feature = "hdr"))]
        if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window)
            && let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            // SAFETY: the surface's own window, which outlives the renderer.
            unsafe { presenter.set_dxgi_window(win32.hwnd.get(), &queue) };
        }

        let output = crate::hdr::output::OutputPass::new(&layer)?;
        #[cfg(feature = "hdr")]
        let hdr_stats = if hdr_scene {
            Some(crate::hdr::stats::HdrStats::new(&layer, &ring)?)
        } else {
            None
        };
        // SAFETY: the instance's own surface and messenger; the renderer
        // keeps it last, so it drops after every clone of the device.
        let teardown = unsafe {
            melon_base::gfx::instance::Teardown::new(
                entry,
                instance.clone(),
                debug,
                (surface_loader.clone(), surface),
            )
        };
        let mut renderer = Self {
            _teardown: teardown,
            layer: std::mem::ManuallyDrop::new(crate::Layer {
                queue,
                device: layer,
            }),
            ring: Some(ring),
            presenter: Some(presenter),
            passes,
            post,
            blur,
            pipeline_cache,
            device_info: gpu.info,
            swapchain,
            pipelines,
            frames,
            ui_vertices,
            gui_uniforms,
            pack_outline: None,
            capture: crate::frame::capture::Capture::default(),
            pictures,
            light_gains: crate::memory::globals::LightGains::default(),
            gpu_timer,
            recording: crate::record::Recording::new(),
            max_texture_side: gpu.limits.max_image_dimension2_d,
            max_color_attachments: gpu.limits.max_color_attachments,
            independent_blend: features.independent_blend(),
            max_stage_samplers: gpu
                .limits
                .max_per_stage_descriptor_samplers
                .min(gpu.limits.max_per_stage_descriptor_sampled_images),
            pack: None,
            freeze: None,
            memory: crate::memory::Memory {
                sky_cube,
                meshes,
                quad_meshes,
                particle_meshes,
                line_meshes,
                index_lists,
                translucent_quads,
                compact,
                quad_table: None,
                textures: resources::textures(&samplers, update_staging),
                tracked_meshes: None,
                quad_sets,
                globals,
            },
            cull: crate::cull::Cull {
                indirect,
                occlusion,
                expand,
            },
            hdr: crate::hdr::Hdr {
                surface_info: crate::hdr::output::SurfaceInfo {
                    color_spaces,
                    hdr_scene,
                    ..Default::default()
                },
                output,
                #[cfg(feature = "hdr")]
                stats: hdr_stats,
            },
        };

        renderer.swapchain.flags.set(
            SwapchainFlag::DepthSampled,
            renderer.cull.occlusion.is_some(),
        );
        renderer.hdr.surface_info.hdr_metadata = renderer
            .presenter
            .as_ref()
            .is_some_and(majestix_vk::Presenter::hdr_metadata_supported);
        renderer.hdr.surface_info.offered = renderer.surface_formats();
        renderer.hdr.surface_info.local_dimming = renderer
            .presenter
            .as_ref()
            .and_then(majestix_vk::Presenter::local_dimming_supported);

        renderer.memory.textures.white = renderer.load_texture(&white)?;
        melon_base::info!(
            "renderer: terrain draws {}{}{}",
            renderer.terrain_path().name(),
            if renderer.cull.expand.is_some() {
                ", expanded on the GPU"
            } else {
                ""
            },
            if renderer.compact_translucent() {
                ", translucent as compact quads"
            } else {
                ""
            }
        );

        Ok(renderer)
    }
}
