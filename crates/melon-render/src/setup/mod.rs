//! Bringing Vulkan up, one step each: instance, device, render passes and
//! pipelines, then the long-lived pools and buffers.

mod pipelines;

use melon_base::gfx::vulkan::{device, features, instance, residency};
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
        residency::warm_up();
        // SAFETY: the window outlives the renderer, which makes every handle itself.
        let Vulkan {
            entry,
            instance:
                instance::Instance {
                    instance,
                    debug,
                    color_spaces,
                    ..
                },
            surface_loader,
            surface,
            gpu,
            features,
            layer,
            queue,
            ring,
            mut presenter,
            pipeline_cache,
            mesh_memory,
        } = unsafe { Vulkan::bring_up(window, enable_validation) }?;
        let depth_format = find_depth_format(&layer)?;
        let surface_format = choose_surface_format(&presenter)?.format;
        let (hdr_scene, scene_format) = scene_format(&layer, hdr_scene, surface_format);
        // The glint is white until a world's resources bind theirs.
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let parts = Parts::new(
            (&layer, &queue, &ring),
            (scene_format, depth_format),
            (&gpu, &features, pipeline_cache.as_ref()),
            mesh_memory,
            &white,
        )?;
        let swapchain = window_swapchain(window, &mut presenter, (scene_format, depth_format))?;
        // HDR10+ to the display goes through a DXGI swapchain on the window.
        #[cfg(all(windows, feature = "hdr"))]
        if let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window)
            && let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            // SAFETY: the surface's own window, which outlives the renderer.
            unsafe { presenter.set_dxgi_window(win32.hwnd.get(), &queue) };
        }
        let hdr = crate::hdr::Hdr {
            surface_info: crate::hdr::output::SurfaceInfo {
                color_spaces,
                hdr_scene,
                ..Default::default()
            },
            output: crate::hdr::output::OutputPass::new(&layer)?,
            #[cfg(feature = "hdr")]
            stats: hdr_scene
                .then(|| crate::hdr::stats::HdrStats::new(&layer, &ring))
                .transpose()?,
        };
        // SAFETY: the instance's own surface and messenger; the renderer
        // keeps it last, so it drops after every clone of the device.
        let teardown = unsafe {
            melon_base::gfx::vulkan::instance::Teardown::new(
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
            passes: parts.passes,
            post: parts.post,
            blur: parts.blur,
            pipeline_cache,
            device_info: gpu.info,
            swapchain,
            pipelines: parts.pipelines,
            frames: resources::create_frames(),
            ui_vertices: parts.ui_vertices,
            gui_uniforms: parts.gui_uniforms,
            pack_outline: None,
            capture: crate::frame::capture::Capture::default(),
            pictures: parts.pictures,
            light_gains: crate::memory::globals::LightGains::default(),
            gpu_timer: parts.gpu_timer,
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
            memory: parts.memory,
            cull: parts.cull,
            hdr,
        };
        renderer.finish_setup(&white)?;
        Ok(renderer)
    }

    /// What is known once the renderer stands: the surface's offers, the
    /// white texture; the terrain's path logged.
    fn finish_setup(&mut self, white: &RgbaImage) -> anyhow::Result<()> {
        self.swapchain
            .flags
            .set(SwapchainFlag::DepthSampled, self.cull.occlusion.is_some());
        self.hdr.surface_info.hdr_metadata = self
            .presenter
            .as_ref()
            .is_some_and(majestix_vk::Presenter::hdr_metadata_supported);
        self.hdr.surface_info.offered = self.surface_formats();
        self.hdr.surface_info.local_dimming = self
            .presenter
            .as_ref()
            .and_then(majestix_vk::Presenter::local_dimming_supported);

        self.memory.textures.white = self.load_texture(white)?;
        melon_base::info!(
            "renderer: terrain draws {}{}{}",
            self.terrain_path().name(),
            if self.cull.expand.is_some() {
                ", expanded on the GPU"
            } else {
                ""
            },
            if self.compact_translucent() {
                ", translucent as compact quads"
            } else {
                ""
            }
        );
        Ok(())
    }
}

/// The instance, surface and device the renderer stands on.
struct Vulkan {
    entry: ash::Entry,
    instance: instance::Instance,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    gpu: device::Gpu,
    features: features::Features,
    layer: majestix_vk::Device,
    queue: majestix_vk::Queue,
    ring: majestix_vk::Frames,
    presenter: majestix_vk::Presenter,
    pipeline_cache: Option<crate::pipeline::cache::PipelineCache>,
    mesh_memory: majestix_vk::MemoryUse,
}

impl Vulkan {
    /// # Safety
    ///
    /// `window` outlives what is made for it.
    unsafe fn bring_up(
        window: &winit::window::Window,
        enable_validation: bool,
    ) -> anyhow::Result<Self> {
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let entry = unsafe { melon_base::gfx::vulkan::loader::load() }?;
        let display = window.display_handle()?.as_raw();
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let made = unsafe { instance::create(&entry, display, enable_validation) }?;
        let (surface_loader, surface) =
            // SAFETY: `instance` is live, and the physical device and surface are its own.
            unsafe { instance::create_surface(&entry, &made.instance, display, window.window_handle()?.as_raw()) }?;

        // SAFETY: `device` is live, and the infos name only its own live handles.
        let gpu = unsafe { device::pick(&made.instance, made.api, &surface_loader, surface) }?;
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let features = unsafe {
            features::probe(
                &made.instance,
                gpu.physical,
                made.api,
                &made.extensions,
                features::GAME,
            )
        };
        // SAFETY: `device` is live, and the infos name only its own live handles.
        let (raw_device, _) = unsafe { device::create(&made.instance, &gpu, &features) }?;
        // SAFETY: made just now from `features.plan` on `gpu.physical`, with one
        // queue of `gpu.queue_family`; the layer is dropped before the instance.
        let layer = unsafe {
            majestix_vk::Device::adopt(
                &made.instance,
                gpu.physical,
                raw_device,
                features.plan.clone(),
                &[(gpu.queue_family, 1)],
            )
        }?;
        if made.labels {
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
        let presenter = unsafe {
            majestix_vk::Presenter::new(
                &layer,
                &entry,
                surface,
                &ring,
                majestix_vk::PresentConfig::default(),
            )
        }?;
        Ok(Self {
            entry,
            instance: made,
            surface_loader,
            surface,
            gpu,
            features,
            layer,
            queue,
            ring,
            presenter,
            pipeline_cache,
            mesh_memory,
        })
    }
}

/// What the renderer draws with: its passes, pipelines, buffers and memory.
struct Parts {
    passes: RenderPasses,
    post: crate::post::gpu::Post,
    pictures: crate::pass::picture::Pictures,
    gui_uniforms: crate::gui_uniforms::GuiUniforms,
    cull: crate::cull::Cull,
    pipelines: crate::Pipelines,
    blur: blur::Blur,
    ui_vertices: crate::UiVertices,
    memory: crate::memory::Memory,
    gpu_timer: crate::query::gpu_timer::GpuTimer,
}

impl Parts {
    /// Them all for a scene of `scene_format` over `depth_format`, as far as
    /// `gpu` and its `features` go; `white` is the glint until a world's.
    fn new(
        (layer, queue, ring): (
            &majestix_vk::Device,
            &majestix_vk::Queue,
            &majestix_vk::Frames,
        ),
        (scene_format, depth_format): (vk::Format, vk::Format),
        (gpu, features, pipeline_cache): (
            &device::Gpu,
            &features::Features,
            Option<&crate::pipeline::cache::PipelineCache>,
        ),
        mesh_memory: majestix_vk::MemoryUse,
        white: &RgbaImage,
    ) -> anyhow::Result<Self> {
        let passes = pipelines::create_render_passes(layer, scene_format, depth_format)?;
        let post = crate::post::gpu::Post::new(layer, queue, scene_format)?;
        let pictures = crate::pass::picture::Pictures::new(layer, scene_format, depth_format)?;
        let globals = crate::memory::globals::GlobalBuffers::new(layer, ring)?;
        let gui_uniforms = crate::gui_uniforms::GuiUniforms::new(layer, queue, ring, white)?;
        let layouts =
            pipelines::create_set_layouts(layer, globals.set_layout(), gui_uniforms.set_layout())?;
        let cull = create_cull(
            layer,
            ring,
            (features.multi_draw(), features.draw_count()),
            depth_format,
            layouts.world.draws,
        )?;
        let pipelines = pipelines::create(
            layer,
            &passes.clear,
            &post.color_pass,
            &layouts,
            features.multi_draw(),
        )?;
        let samplers = resources::create_samplers(layer)?;
        let blur = blur::Blur::new(
            layer,
            scene_format,
            &passes.clear,
            layouts.texture,
            samplers.linear,
            pipeline_cache.map(crate::pipeline::cache::PipelineCache::handle),
        )?;
        let ui_vertices = crate::UiVertices::new(layer, queue, ring)?;
        let compact = (pipelines.translucent_compact.is_some() && cull.indirect.is_some())
            .then(|| crate::memory::compact::Compact::new(layer, layouts.world.compact));
        // Rewrites up to 1 MiB keep their buffer; none is under 64 KiB.
        let textures = resources::textures(
            &samplers,
            majestix_vk::Staging::new(layer, ring, 1 << 20, 64 * 1024),
        );
        let quad_sets = crate::memory::quad_table::QuadSets::new(layer, layouts.world.table);
        let memory = create_memory(
            layer,
            (queue, ring),
            mesh_memory,
            (compact, textures, quad_sets, globals),
        )?;
        let gpu_timer = crate::query::gpu_timer::GpuTimer::new(
            layer,
            &gpu.limits,
            gpu.timestamp_bits,
            MAX_FRAMES_IN_FLIGHT,
            features.statistics(),
        );
        Ok(Self {
            passes,
            post,
            pictures,
            gui_uniforms,
            cull,
            pipelines,
            blur,
            ui_vertices,
            memory,
            gpu_timer,
        })
    }
}

/// The swapchain state for `window`'s size, `presenter` set up for it.
fn window_swapchain(
    window: &winit::window::Window,
    presenter: &mut majestix_vk::Presenter,
    (scene_format, depth_format): (vk::Format, vk::Format),
) -> anyhow::Result<crate::Swapchain> {
    let size = window.inner_size();
    let window_extent = vk::Extent2D {
        width: size.width.max(1),
        height: size.height.max(1),
    };
    // What the presenter will grant, known before its first swapchain:
    // the post chains are loaded before the first frame.
    let can_copy = vk::ImageUsageFlags::from_raw(presenter.capabilities()?.supported_usage_flags)
        .contains(vk::ImageUsageFlags::TRANSFER_SRC);
    let swapchain = resources::swapchain(window_extent, scene_format, depth_format, can_copy);
    presenter.set_config(swapchain.present_config());
    Ok(swapchain)
}

/// The scene's format: 16-bit float for full HDR (`hdr_scene`) where
/// every device draws, blends and samples it, else the surface's; and
/// whether it is HDR's.
fn scene_format(
    layer: &majestix_vk::Device,
    hdr_scene: bool,
    surface_format: vk::Format,
) -> (bool, vk::Format) {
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
    if hdr_scene {
        melon_base::info!("renderer: full HDR, the scene in {HDR_SCENE_FORMAT:?}");
        (true, HDR_SCENE_FORMAT)
    } else {
        (false, surface_format)
    }
}

/// The terrain's multi-draw buffers, their occlusion culling and their
/// expansion, as far as the device (`multi_draw`, `draw_count`) and the
/// depth format allow.
fn create_cull(
    layer: &majestix_vk::Device,
    ring: &majestix_vk::Frames,
    (multi_draw, draw_count): (bool, bool),
    depth_format: vk::Format,
    draws: majestix_vk::DescriptorSetLayout,
) -> anyhow::Result<crate::cull::Cull> {
    let indirect = multi_draw
        .then(|| crate::cull::indirect::DrawBuffers::new(layer, MAX_FRAMES_IN_FLIGHT, draws));
    // Level 0 of its pyramid is read from the depth buffer.
    let depth_readable = layer
        .format_properties(depth_format)
        .optimal_tiling_features
        .contains(vk::FormatFeatureFlags::SAMPLED_IMAGE);
    // The culled draws are counted on the GPU.
    let occlusion = if draw_count
        && layer.has_draw_indirect_count()
        && indirect.is_some()
        && depth_readable
        && crate::cull::occlusion::wanted()
    {
        Some(crate::cull::occlusion::Occlusion::new(
            layer,
            MAX_FRAMES_IN_FLIGHT,
        )?)
    } else {
        None
    };
    let expand = if indirect.is_some() && crate::cull::expand::wanted() {
        Some(crate::cull::expand::Expand::new(layer, ring)?)
    } else {
        None
    };
    Ok(crate::cull::Cull {
        indirect,
        occlusion,
        expand,
    })
}

/// The sky cube, the meshes' arenas, and the rest of the memory made before.
fn create_memory(
    layer: &majestix_vk::Device,
    (queue, ring): (&majestix_vk::Queue, &majestix_vk::Frames),
    mesh_memory: majestix_vk::MemoryUse,
    (compact, textures, quad_sets, globals): (
        Option<crate::memory::compact::Compact>,
        crate::Textures,
        crate::memory::quad_table::QuadSets,
        crate::memory::globals::GlobalBuffers,
    ),
) -> anyhow::Result<crate::memory::Memory> {
    use mesh_arena::{Kind, MeshArena};
    Ok(crate::memory::Memory {
        sky_cube: resources::create_sky_cube(layer, queue)?,
        meshes: MeshArena::new(layer, queue, ring, Kind::Vertices, mesh_memory)?,
        quad_meshes: MeshArena::new(layer, queue, ring, Kind::Quads, mesh_memory)?,
        particle_meshes: MeshArena::new(layer, queue, ring, Kind::Instances, mesh_memory)?,
        line_meshes: MeshArena::new(layer, queue, ring, Kind::Instances, mesh_memory)?,
        index_lists: MeshArena::new(layer, queue, ring, Kind::Indices, mesh_memory)?,
        translucent_quads: MeshArena::new(layer, queue, ring, Kind::Quads, mesh_memory)?,
        compact,
        quad_table: None,
        textures,
        tracked_meshes: None,
        quad_sets,
        globals,
    })
}
