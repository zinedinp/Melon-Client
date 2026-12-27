//! Setting the renderer up, one step each: the platform's device, render
//! passes and pipelines, then the long-lived pools and buffers.

mod pipelines;

mod resources;

use crate::SwapchainFlag;
use crate::pipeline::Formats;
use crate::shaders::{Code, Shader};
use crate::{MAX_FRAMES_IN_FLIGHT, Platform, Renderer, memory::mesh_arena, post::blur};
use image::RgbaImage;
use majestix_core::backend::{Backend, Device as _};
use majestix_core::desc::{Extent, Format, TextureUsage};
use melon_base::gfx::ui::UiShaders;

/// The scene's format in full HDR.
const HDR_SCENE_FORMAT: Format = Format::Rgba16Sfloat;

impl<P: Platform> Renderer<P> {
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
        let depth_format = started.depth_format;
        let (hdr_scene, scene_format) = scene_format::<P::B>(
            &started.device,
            hdr_scene && P::HDR_SCENE,
            started.surface_format,
        );
        let output = P::output(&mut started, window, hdr_scene)?;
        let crate::Started {
            device: layer,
            frames: ring,
            mut presenter,
            info,
            limits,
            mesh_memory,
            timer,
            kept,
            ..
        } = started;
        let formats = Formats {
            color: scene_format,
            depth: Some(depth_format),
            samples: 1,
        };
        // The glint is white until a world's resources bind theirs.
        let white = RgbaImage::from_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        let parts = Parts::<P::B>::new(
            (&layer, &ring),
            (formats, depth_format),
            (mesh_memory, P::shader),
            &white,
        )?;
        let swapchain = window_swapchain::<P::B, _>(
            window,
            (&mut presenter, &output),
            (scene_format, depth_format),
        );
        let mut renderer = Self {
            device: std::mem::ManuallyDrop::new(layer),
            ring: Some(ring),
            presenter: Some(presenter),
            post: parts.post,
            blur: parts.blur,
            aa: crate::aa::Aa::new(),
            inputs: crate::pass::inputs::Inputs::new(),
            oit: crate::pass::oit::Oit::new(),
            device_info: info,
            swapchain,
            pipelines: parts.pipelines,
            multisampled: Vec::new(),
            frames: resources::create_frames(),
            ui_vertices: parts.ui_vertices,
            gui_uniforms: parts.gui_uniforms,
            pack_outline: None,
            capture: crate::frame::capture::Capture::default(),
            pictures: parts.pictures,
            light_gains: crate::memory::globals::LightGains::default(),
            gpu_timer: timer,
            recording: crate::record::Recording::new(),
            max_texture_side: limits.max_texture_side,
            max_color_attachments: limits.max_color_attachments,
            independent_blend: limits.independent_blend,
            max_stage_samplers: limits.max_stage_samplers,
            pack: None,
            freeze: None,
            memory: parts.memory,
            cull: parts.cull,
            output,
            kept,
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
        // The terrain's set 5 stands from the start, white until a target
        // of the frame's own is made.
        self.create_inputs_set()?;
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
struct Parts<B: Backend> {
    post: crate::post::gpu::Post<B>,
    pictures: crate::pass::picture::Pictures<B>,
    gui_uniforms: crate::GuiUniforms<B>,
    cull: crate::cull::Cull<B>,
    pipelines: crate::Pipelines<B>,
    blur: blur::Blur<B>,
    ui_vertices: crate::UiVertices<B>,
    memory: crate::memory::Memory<B>,
}

impl<B: UiShaders> Parts<B> {
    /// Them all for `scene`'s targets, over `depth_format`, as far as the
    /// device's features go, Melon's shaders from `code`; `white` is the
    /// glint until a world's.
    fn new(
        (layer, ring): (&B::Device, &B::Frames),
        (scene, depth_format): (Formats, Format),
        (mesh_memory, code): (majestix_core::desc::Memory, Code<B>),
        white: &RgbaImage,
    ) -> anyhow::Result<Self> {
        use majestix_core::backend::Features;
        let features = layer.features();
        let multi_draw = features.contains(Features::MULTI_DRAW_INDIRECT);
        // The culling and the expansion are compute; OpenGL may multi-draw
        // without it (`melon-render-opengl`).
        let compute = multi_draw && features.contains(Features::COMPUTE);
        let draw_count = compute && features.contains(Features::INDIRECT_COUNT);
        let compact = multi_draw && features.contains(Features::STORAGE_IN_VERTEX);
        let post = crate::post::gpu::Post::new(layer, scene.color)?;
        let pictures = crate::pass::picture::Pictures::default();
        let globals = crate::memory::globals::GlobalBuffers::new(layer, ring)?;
        let (gui_uniforms, glint) = crate::GuiUniforms::new(layer, ring, white)?;
        // The outline's target, one sample a texel whatever the scene's.
        let color = Formats {
            depth: None,
            samples: 1,
            ..scene
        };
        let cull = create_cull::<B>(
            (layer, ring),
            (multi_draw, compute, draw_count),
            depth_format,
            code,
        )?;
        let pipelines = pipelines::create::<B>(layer, (scene, color), compact, code)?;
        let samplers = resources::create_samplers(layer)?;
        let blur = blur::Blur::new(
            layer,
            scene.color,
            scene,
            samplers.linear,
            (code(layer, Shader::BlurVert), code(layer, Shader::BlurFrag)),
        )?;
        let ui_vertices = crate::UiVertices::new(layer, ring)?;
        let compact = (pipelines.translucent_compact.is_some() && cull.indirect.is_some())
            .then(|| crate::memory::compact::Compact::new(layer, ring));
        // Rewrites up to 1 MiB keep their buffer; none is under 64 KiB.
        let mut textures =
            resources::textures(&samplers, layer.create_staging(ring, 1 << 20, 64 * 1024));
        textures.pending_inits.push(glint);
        let quad_sets = crate::memory::quad_table::QuadSets::new(layer);
        let memory = create_memory(
            layer,
            ring,
            mesh_memory,
            (compact, textures, quad_sets, globals),
        )?;
        Ok(Self {
            post,
            pictures,
            gui_uniforms,
            cull,
            pipelines,
            blur,
            ui_vertices,
            memory,
        })
    }
}

/// The swapchain state for `window`'s size, `presenter` set up for it
/// through `output`.
fn window_swapchain<B: Backend, O: crate::output::Output<B>>(
    window: &winit::window::Window,
    (presenter, output): (&mut B::Presenter, &O),
    (scene_format, depth_format): (Format, Format),
) -> crate::Swapchain<B> {
    let size = melon_base::gfx::drawable_size(window, window.inner_size());
    let window_extent = Extent::new(size.width.max(1), size.height.max(1));
    // What the presenter will grant, known before its first swapchain:
    // the post chains are loaded before the first frame.
    let can_copy = output.copyable(presenter);
    let swapchain = resources::swapchain(window_extent, scene_format, depth_format, can_copy);
    output.configure(presenter, swapchain.pacing());
    swapchain
}

/// The scene's format: 16-bit float for full HDR (`hdr_scene`) where
/// every device draws, blends and samples it, else the surface's; and
/// whether it is HDR's.
fn scene_format<B: Backend>(
    layer: &B::Device,
    hdr_scene: bool,
    surface_format: Format,
) -> (bool, Format) {
    let hdr_scene = cfg!(feature = "hdr")
        && hdr_scene
        && layer.supports(
            HDR_SCENE_FORMAT,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        )
        && layer.can_blend(HDR_SCENE_FORMAT);
    if hdr_scene {
        melon_base::info!("renderer: full HDR, the scene in {HDR_SCENE_FORMAT:?}");
        (true, HDR_SCENE_FORMAT)
    } else {
        (false, surface_format)
    }
}

/// The terrain's multi-draw buffers, their occlusion culling and their
/// expansion, as far as the device (`multi_draw`, `compute`, `draw_count`) and the
/// depth format allow.
fn create_cull<B: Backend>(
    (layer, ring): (&B::Device, &B::Frames),
    (multi_draw, compute, draw_count): (bool, bool, bool),
    depth_format: Format,
    code: Code<B>,
) -> anyhow::Result<crate::cull::Cull<B>> {
    // Gathered on every device; drawn as multi-draws where there are.
    let indirect = Some(crate::cull::indirect::DrawBuffers::new(
        layer,
        MAX_FRAMES_IN_FLIGHT,
        multi_draw,
    ));
    // Level 0 of its pyramid is read from the depth buffer.
    let depth_readable = layer.supports(depth_format, TextureUsage::SAMPLED);
    // The culled draws are counted on the GPU.
    let occlusion = if draw_count && depth_readable && crate::cull::occlusion::wanted() {
        Some(crate::cull::occlusion::Occlusion::new(
            layer,
            MAX_FRAMES_IN_FLIGHT,
            &crate::cull::occlusion::Shaders::of(layer, code),
        )?)
    } else {
        None
    };
    // Expanded by compute, where the device has it with multi-draws.
    let expand = if compute && crate::cull::expand::wanted() {
        Some(crate::cull::expand::Expand::new(
            layer,
            ring,
            code(layer, Shader::ExpandComp),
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
fn create_memory<B: Backend>(
    layer: &B::Device,
    ring: &B::Frames,
    mesh_memory: majestix_core::desc::Memory,
    (compact, textures, quad_sets, globals): (
        Option<crate::memory::compact::Compact<B>>,
        crate::Textures<B>,
        crate::memory::quad_table::QuadSets<B>,
        crate::memory::globals::GlobalBuffers<B>,
    ),
) -> anyhow::Result<crate::memory::Memory<B>> {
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
