//! Setting the renderer up, one step each: the platform's device, render
//! passes and pipelines, then the long-lived pools and buffers.

mod pipelines;

use melon_base::gfx::vulkan::device;
use melon_base::gfx::vulkan::features::Features;
mod resources;

use crate::platform::{OnVulkan, VulkanStarted};
use crate::SwapchainFlag;
use crate::{
    MAX_FRAMES_IN_FLIGHT, Renderer, choose_surface_format, find_depth_format, memory::mesh_arena,
    post::blur,
};
use crate::pipeline::Formats;
use ash::vk;
use image::RgbaImage;
use majestix_core::desc::{Extent, Format};
use melon_base::gfx::vulkan::vk_util::named;

/// The scene's format in full HDR.
const HDR_SCENE_FORMAT: Format = Format::Rgba16Sfloat;

impl<P: OnVulkan> Renderer<P> {
    /// A renderer for `window`; `hdr_scene` draws the scene in 16-bit
    /// float for full HDR, every pipeline built for it (so only at start).
    ///
    /// # Errors
    ///
    /// When the API can't be loaded, no device fits, or a resource can't be made.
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
        // SAFETY: the window outlives the renderer, which makes every handle itself.
        let mut started = unsafe { P::bring_up(window, enable_validation) }?;
        let pipeline_cache = crate::pipeline::cache::PipelineCache::open(&started.device);
        let depth_format = named(find_depth_format(&started.device)?)?;
        let surface_format = named(choose_surface_format(&started.presenter)?.format)?;
        let (hdr_scene, scene_format) = scene_format(&started.device, hdr_scene, surface_format);
        let output = P::output(&mut started, window, hdr_scene)?;
        let VulkanStarted {
            gpu,
            device: layer,
            queue,
            frames: ring,
            mut presenter,
            mesh_memory,
            ..
        } = started;
        let formats = Formats {
            color: scene_format,
            depth: Some(depth_format),
        };
        // The glint is white until a world's resources bind theirs.
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let parts = Parts::new(
            (&layer, &ring),
            (formats, depth_format),
            &gpu,
            mesh_memory,
            &white,
        )?;
        let swapchain = window_swapchain(
            window,
            (&mut presenter, &output),
            (scene_format, depth_format),
        )?;
        let features = &gpu.features;
        let mut renderer = Self {
            platform: std::marker::PhantomData,
            layer: std::mem::ManuallyDrop::new(crate::Layer {
                queue,
                device: layer,
            }),
            ring: Some(ring),
            presenter: Some(presenter),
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
            output,
        };
        renderer.finish_setup(&white)?;
        Ok(renderer)
    }

    /// What is known once the renderer stands: the white texture; the
    /// terrain's path logged.
    fn finish_setup(&mut self, white: &RgbaImage) -> anyhow::Result<()> {
        self.swapchain
            .flags
            .set(SwapchainFlag::DepthSampled, self.cull.occlusion.is_some());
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

/// What the renderer draws with: its passes, pipelines, buffers and memory.
struct Parts {
    post: crate::post::gpu::Post,
    pictures: crate::pass::picture::Pictures,
    gui_uniforms: crate::GuiUniforms<majestix_vk::Vulkan>,
    cull: crate::cull::Cull,
    pipelines: crate::Pipelines,
    blur: blur::Blur,
    ui_vertices: crate::UiVertices<majestix_vk::Vulkan>,
    memory: crate::memory::Memory,
    gpu_timer: crate::query::gpu_timer::GpuTimer,
}

impl Parts {
    /// Them all for `scene`'s targets, over `depth_format`, as far as
    /// `gpu` and its `features` go; `white` is the glint until a world's.
    fn new(
        (layer, ring): (&majestix_vk::Device, &majestix_vk::Frames),
        (scene, depth_format): (Formats, Format),
        gpu: &device::Gpu,
        mesh_memory: majestix_core::desc::Memory,
        white: &RgbaImage,
    ) -> anyhow::Result<Self> {
        let features: &Features = &gpu.features;
        let post = crate::post::gpu::Post::new(layer, scene.color)?;
        let pictures = crate::pass::picture::Pictures::default();
        let globals = crate::memory::globals::GlobalBuffers::new(layer, ring)?;
        let (gui_uniforms, glint) = crate::GuiUniforms::new(layer, ring, white)?;
        let color = Formats {
            depth: None,
            ..scene
        };
        let cull = create_cull(
            layer,
            ring,
            (features.multi_draw(), features.draw_count()),
            depth_format,
        )?;
        let pipelines = pipelines::create(
            layer,
            scene,
            color,
            features.multi_draw(),
        )?;
        let samplers = resources::create_samplers(layer)?;
        let blur = blur::Blur::new(
            layer,
            scene.color,
            scene,
            samplers.linear,
            (&crate::pipeline::blur::VERT_SPV, &crate::pipeline::blur::FRAG_SPV),
        )?;
        let ui_vertices = crate::UiVertices::new(layer, ring)?;
        let compact = (pipelines.translucent_compact.is_some() && cull.indirect.is_some())
            .then(|| crate::memory::compact::Compact::new(layer, ring));
        // Rewrites up to 1 MiB keep their buffer; none is under 64 KiB.
        let mut textures = resources::textures(
            &samplers,
            majestix_vk::Staging::new(layer, ring, 1 << 20, 64 * 1024),
        );
        textures.pending_inits.push(glint);
        let quad_sets = crate::memory::quad_table::QuadSets::new(layer);
        let memory = create_memory(
            layer,
            ring,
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

/// The swapchain state for `window`'s size, `presenter` set up for it
/// through `output`.
fn window_swapchain<O: crate::output::Output<majestix_vk::Vulkan>>(
    window: &winit::window::Window,
    (presenter, output): (&mut majestix_vk::Presenter, &O),
    (scene_format, depth_format): (Format, Format),
) -> anyhow::Result<crate::Swapchain> {
    let size = window.inner_size();
    let window_extent = Extent::new(size.width.max(1), size.height.max(1));
    // What the presenter will grant, known before its first swapchain:
    // the post chains are loaded before the first frame.
    let can_copy = vk::ImageUsageFlags::from_raw(presenter.capabilities()?.supported_usage_flags)
        .contains(vk::ImageUsageFlags::TRANSFER_SRC);
    let swapchain = resources::swapchain(window_extent, scene_format, depth_format, can_copy);
    output.configure(presenter, swapchain.pacing());
    Ok(swapchain)
}

/// The scene's format: 16-bit float for full HDR (`hdr_scene`) where
/// every device draws, blends and samples it, else the surface's; and
/// whether it is HDR's.
fn scene_format(
    layer: &majestix_vk::Device,
    hdr_scene: bool,
    surface_format: Format,
) -> (bool, Format) {
    let hdr_scene = cfg!(feature = "hdr") && hdr_scene && {
        let wanted = vk::FormatFeatureFlags::COLOR_ATTACHMENT
            | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND
            | vk::FormatFeatureFlags::SAMPLED_IMAGE
            | vk::FormatFeatureFlags::TRANSFER_SRC;
        layer
            .format_properties(majestix_vk::format::from_desc(HDR_SCENE_FORMAT))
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
    depth_format: Format,
) -> anyhow::Result<crate::cull::Cull> {
    let indirect =
        multi_draw.then(|| crate::cull::indirect::DrawBuffers::new(layer, MAX_FRAMES_IN_FLIGHT));
    // Level 0 of its pyramid is read from the depth buffer.
    let depth_readable = layer
        .format_properties(majestix_vk::format::from_desc(depth_format))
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
            &crate::cull::occlusion::SPIRV,
        )?)
    } else {
        None
    };
    let expand = if indirect.is_some() && crate::cull::expand::wanted() {
        Some(crate::cull::expand::Expand::new(
            layer,
            ring,
            &crate::cull::expand::EXPAND_SPV,
        )?)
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
    ring: &majestix_vk::Frames,
    mesh_memory: majestix_core::desc::Memory,
    (compact, textures, quad_sets, globals): (
        Option<crate::memory::compact::Compact>,
        crate::Textures,
        crate::memory::quad_table::QuadSets,
        crate::memory::globals::GlobalBuffers,
    ),
) -> anyhow::Result<crate::memory::Memory> {
    use mesh_arena::{Kind, MeshArena};
    Ok(crate::memory::Memory {
        sky_cube: melon_base::gfx::uploads::Filled::new(
            layer,
            ring,
            &crate::pipeline::sky::CUBE_VERTICES,
            majestix_core::desc::BufferUsage::VERTEX,
        )?,
        meshes: MeshArena::new(layer, ring, Kind::Vertices, mesh_memory)?,
        quad_meshes: MeshArena::new(layer, ring, Kind::Quads, mesh_memory)?,
        particle_meshes: MeshArena::new(layer, ring, Kind::Instances, mesh_memory)?,
        line_meshes: MeshArena::new(layer, ring, Kind::Instances, mesh_memory)?,
        index_lists: MeshArena::new(layer, ring, Kind::Indices, mesh_memory)?,
        translucent_quads: MeshArena::new(layer, ring, Kind::Quads, mesh_memory)?,
        compact,
        quad_table: crate::memory::quad_table::QuadTable::new(layer, ring),
        textures,
        tracked_meshes: None,
        quad_sets,
        globals,
    })
}
