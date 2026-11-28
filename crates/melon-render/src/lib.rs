//! Vulkan renderer: device, swapchain, textures, meshes and six pipelines.
//!
//! Every `unsafe` block leans on three rules: each Vulkan handle is made by the
//! one device and outlives its uses; nothing a frame in flight reads is changed
//! or destroyed before that frame's fence (or a device wait); a command buffer
//! is recorded by one thread at a time.

mod blur;
mod capture;
mod context;
pub mod expand;
mod frame;
mod globals;
mod gpu_timer;
mod indirect;
mod mesh_arena;
mod occlusion;
#[cfg(feature = "hdr")]
mod hdr_stats;
pub mod output;
pub mod pack_outline;
pub mod pack_shaders;
mod picture;
mod pipeline;
mod pipeline_cache;
pub mod post;
mod quad_table;
mod record;
mod resources;
mod submit;
mod swapchain;
#[cfg(test)]
mod vk_check;

pub use globals::LightGains;
pub use capture::FrameCapture;
#[cfg(feature = "hdr")]
pub use capture::HdrCapture;
pub use gpu_timer::PassStats;
use melon_base::gfx::quad;
use melon_base::gfx::residency::Residency;
use melon_base::gfx::{DeviceInfo, TextureId};
use melon_base::gfx::{descriptor_pools, gui_uniforms, staging, texture, texture_update, vk_util};
pub use picture::{PictureDraw, pixel_projection};
use vk_util::{
    PassStart, Place, choose_surface_format, create_buffer, create_depth_image, create_render_pass,
    create_sampler, find_depth_format,
};

pub use frame::{
    Blending, Blur, CelestialDraw, ChunkDraw, CloudDraw, EntityDraw, Frame, Glint, LineDraw,
    LineStyle, ParticleDraw, QuadCorner, RenderLayer, SceneFrame, SectionCull, SectionDraw,
    SectionRecord, Sky, SkyKind, TerrainMesh, WeatherDraw, WorldDraw,
};

use ash::vk;
use melon_base::gfx::suballoc;
use melon_base::gfx::ui_vertices::{UiVertices, VERTEX_CAPACITY};
use numerobis::vulkan::swapchain::PresentMode;

const MAX_FRAMES_IN_FLIGHT: usize = 2;
/// Descriptor sets for 2D textures and cube maps in the first pool. Every
/// baked item icon is one; a full pool is followed by one twice its size
/// (see [`descriptor_pools`]).
const MAX_TEXTURES: u32 = 4096;

/// A resource pack's replacement for one of vanilla's GUI shaders, compiled to SPIR-V.
pub struct GuiShader {
    pub program: quad::Program,
    pub vert: Vec<u32>,
    pub frag: Vec<u32>,
    /// The vertex attribute locations `vert` reads.
    pub inputs: Vec<u32>,
}

/// Handle to a cubemap (sky / panorama).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CubeMapId(pub usize);

/// Handle to an uploaded mesh ([`WorldVertex`](melon_world::mesh::WorldVertex) list).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MeshId(pub usize);

/// Handle to an uploaded list of [`TerrainQuad`](melon_world::mesh::TerrainQuad)s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QuadMeshId(pub usize);

/// Handle to an uploaded list of [`ParticleQuad`](melon_world::particle::mesh::ParticleQuad)s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParticleMeshId(pub usize);

/// Handle to an uploaded list of [`LineSegment`](melon_world::mesh::LineSegment)s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineMeshId(pub usize);

/// Handle to an uploaded index list ([`quad_index_list`](melon_world::mesh::quad_index_list)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IndexMeshId(pub usize);

pub struct Renderer {
    /// Keeps the Vulkan loader loaded.
    _entry: ash::Entry,
    instance: ash::Instance,
    debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    physical_device: vk::PhysicalDevice,
    mem_props: vk::PhysicalDeviceMemoryProperties,
    /// Where mesh blocks go, and the VRAM budget.
    residency: Residency,
    /// `layer`'s device, for the calls the renderer still makes itself.
    device: ash::Device,
    /// majestix-vk's device and queue.
    layer: std::mem::ManuallyDrop<Layer>,
    /// The frames in flight; lent out while a frame is rendered.
    ring: Option<majestix_vk::Frames>,
    /// The swapchain; lent out while a frame is rendered.
    presenter: Option<majestix_vk::Presenter>,
    /// The passes in use: `pass_sets[0]` into the swapchain, `[1]` into the HDR output's scene image.
    passes: context::RenderPasses,
    /// Full HDR's light groups.
    light_gains: globals::LightGains,
    pass_sets: [context::RenderPasses; 2],
    /// Post effect chains.
    post: post::gpu::Post,
    /// The menu background blur.
    blur: blur::Blur,
    /// What the pipelines are built with, saved on drop.
    pipeline_cache: Option<pipeline_cache::PipelineCache>,
    device_info: DeviceInfo,

    swapchain: Swapchain,
    pipelines: Pipelines,
    frames: Frames,
    ui_vertices: UiVertices,
    /// Static cube for the sky pass, uploaded once at startup.
    sky_cube: SkyCube,
    /// Entity, fluid and other vertex meshes, slices of a few device-local buffers.
    meshes: mesh_arena::MeshArena,
    /// Terrain [`TerrainQuad`](melon_world::mesh::TerrainQuad) lists, the same way.
    quad_meshes: mesh_arena::MeshArena,
    /// The particles' [`ParticleQuad`](melon_world::particle::mesh::ParticleQuad)s, rebuilt every frame.
    particle_meshes: mesh_arena::MeshArena,
    /// The block outline's and the gizmos' [`LineSegment`](melon_world::mesh::LineSegment)s.
    line_meshes: mesh_arena::MeshArena,
    /// The translucent terrain's index lists, sorted far to near.
    index_lists: mesh_arena::MeshArena,
    /// Every baked block quad's corners, which terrain quads index.
    quad_table: Option<quad_table::QuadTable>,
    /// What the command buffer being recorded has bound and pushed.
    recording: record::Recording,
    textures: Textures,
    /// `maxImageDimension2D`.
    max_texture_side: u32,
    /// The ids of meshes uploaded since [`Renderer::track_textures`].
    tracked_meshes: Option<Vec<MeshId>>,
    /// GPU time per pass, for F3.
    gpu_timer: gpu_timer::GpuTimer,
    /// The buffers of the terrain's multi-draws; `None` when the device can't draw indirect.
    indirect: Option<indirect::DrawBuffers>,
    /// Occlusion culling of those multi-draws; `None` without them, or when turned off.
    occlusion: Option<occlusion::Occlusion>,
    /// Their expansion per visible section on the GPU; `None` without them, or when turned off.
    expand: Option<expand::Expand>,
    /// A set per terrain mesh buffer, binding it for the shader (set 4).
    quad_sets: quad_table::QuadSets,
    /// The fog and the dimension's light, per frame in flight.
    globals: globals::GlobalBuffers,
    /// Vanilla's GUI uniform blocks, for pack shaders, per frame in flight.
    gui_uniforms: gui_uniforms::GuiUniforms,
    /// Pack `rendertype_outline`, when a pack ships it (Lumiere portals).
    pack_outline: Option<pack_outline::PackOutline>,
    /// A frame asked for by [`Renderer::request_capture`].
    capture: capture::Capture,
    /// Targets of [`PictureDraw`]s.
    pictures: picture::Pictures,
    /// The Vulkan side of HDR, for the HDR screen.
    surface_info: output::SurfaceInfo,
    /// The HDR output pass, used while the swapchain isn't the scene's SDR.
    output: output::OutputPass,
    /// Full HDR's frame statistics for the HDR10+ curve.
    #[cfg(feature = "hdr")]
    hdr_stats: Option<hdr_stats::HdrStats>,
}

/// majestix-vk's device and queue, dropped by hand in [`Drop`]: after the
/// renderer's own handles, before the surface and the instance.
struct Layer {
    queue: majestix_vk::Queue,
    device: majestix_vk::Device,
}

/// What is sized with the presenter's swapchain, rebuilt with it.
struct Swapchain {
    /// The window's size, which the next swapchain is made for.
    window: vk::Extent2D,
    extent: vk::Extent2D,
    /// `Options.enableVsync`.
    vsync: bool,
    /// A present mode asked for by name, overriding `vsync` when offered.
    requested: Option<PresentMode>,
    /// What the current swapchain presents with.
    present_mode: PresentMode,
    images: Vec<vk::Image>,
    /// The presenter's images as colour attachments, majestix-vk's.
    views: Vec<majestix_vk::ImageView>,
    format: vk::Format,
    /// Whether the images can be copied from, which the blur needs.
    can_copy: bool,
    depth_format: vk::Format,
    /// Whether the depth buffer can be read by shaders (a post chain is on).
    depth_sampled: bool,
    /// One depth buffer shared by every framebuffer.
    depth: DepthImage,
    framebuffers: Vec<vk::Framebuffer>,
    /// The HDR output's UI layer and the depth buffer; null without it.
    ui_framebuffer: vk::Framebuffer,
    /// Where the frame's colour rests between passes: `PRESENT_SRC_KHR` in
    /// the swapchain, `COLOR_ATTACHMENT_OPTIMAL` in the HDR output's scene image.
    rest: vk::ImageLayout,
    /// The outputs asked of the presenter, best first.
    outputs: Vec<numerobis::vulkan::swapchain::Output>,
}

/// The pipelines, all sharing one descriptor set layout.
struct Pipelines {
    layout: vk::DescriptorSetLayout,
    /// The UI's, one per blend mode ([`quad::BlendMode`]), and a resource pack's replacements.
    ui: pipeline::ui::UiPipelines,
    sky: pipeline::Pass,
    /// [`pipeline::world`] without `discard`, for fully opaque terrain.
    solid: pipeline::Pass,
    /// Terrain with holes, and entities.
    world: pipeline::Pass,
    /// [`pipeline::world`]'s blended variant, for blob shadows and other overlays.
    translucent: pipeline::Pass,
    /// The blended variant that writes depth, for translucent terrain.
    translucent_terrain: pipeline::Pass,
    /// Its multi-draw variant; `None` without multi-draws.
    translucent_terrain_indirect: Option<pipeline::Pass>,
    /// Added on: lightning bolts.
    lightning: pipeline::Pass,
    /// Slid and added on: charged creepers, the wither's armor.
    energy_swirl: pipeline::Pass,
    /// Slid and blended: the breeze's wind.
    scrolled: pipeline::Pass,
    /// Text displays: blended, depth written.
    text: pipeline::Pass,
    /// See-through models: blended, depth written, not offset.
    entity_translucent: pipeline::Pass,
    /// Fancy clouds: blended, no back-face cull.
    clouds: pipeline::Pass,
    /// Rain and snow: blended, no cull.
    weather: pipeline::Pass,
    /// Sun, moon and stars (`RenderPipelines.CELESTIAL`).
    celestial: pipeline::Pass,
    /// The sky's colour, faded into the fog (`RenderPipelines.SKY`).
    sky_disc: pipeline::Pass,
    /// Dusk's glow and the end's sky: blended, no fog.
    sky_glow: pipeline::Pass,
    /// Block cracks, multiplied onto the block (`RenderPipelines.CRUMBLING`).
    crumbling: pipeline::Pass,
    /// The boat's water patch: depth only.
    water_mask: pipeline::Pass,
    /// Glowing entities' flat colour, into the entity outline target.
    outline: pipeline::Pass,
    /// Enchantment glint overlay.
    glint: pipeline::Pass,
    /// The block outline and the gizmos: [`LineStyle`]'s pipelines, `LINES`,
    /// `LINES_DEPTH_BIAS`, `LINES_TRANSLUCENT` and
    /// `LINES_TRANSLUCENT_NO_DEPTH_WRITE`.
    lines: [pipeline::Pass; 4],
    /// The sets after the texture's that the world pipelines share.
    layouts: pipeline::world::Layouts,
    /// Terrain from [`TerrainQuad`](melon_world::mesh::TerrainQuad)s.
    terrain: [pipeline::Pass; 2],
    /// [`ParticleQuad`](melon_world::particle::mesh::ParticleQuad)s: cut out, then blended.
    particles: [pipeline::Pass; 2],
}

/// The frames in flight.
struct Frames {
    /// For [`texture_update::submit_now`]'s one-off uploads.
    command_pool: vk::CommandPool,
    /// Which frame in flight is being recorded.
    current: usize,
    /// Frames rendered so far.
    number: u64,
    /// By frame in flight: the [`Self::number`] of the frame it last
    /// submitted, 0 once its fence was waited on.
    submitted: [u64; MAX_FRAMES_IN_FLIGHT],
    /// Where the last [`Renderer::render`] waited.
    last_waits: FrameWaits,
    /// The post chains the last world frame ran, the entity outline's left
    /// out (`GameRenderer.getAppliedPostEffects`).
    applied_post_effects: Vec<String>,
}

impl Frames {
    /// The oldest frame the GPU may still run: whatever only earlier frames
    /// used can be reused or destroyed. Frames that end before they are
    /// submitted (an allocation failing) count up [`Self::number`] without
    /// taking a fence, so a count of frames since is not enough.
    fn oldest_in_flight(&self) -> u64 {
        self.submitted
            .iter()
            .copied()
            .filter(|&n| n != 0)
            .min()
            .unwrap_or(u64::MAX)
    }
}

/// What one [`Renderer::render`] spent blocked, for the F3 profiler.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameWaits {
    /// On fences.
    pub gpu: std::time::Duration,
    /// In `acquire_next_image`.
    pub acquire: std::time::Duration,
    /// In `queue_present`, which some drivers block in.
    pub present: std::time::Duration,
    /// Recording the commands, past the waits for the frame's slot and
    /// image, but for the scene's and the UI's draws.
    pub record: std::time::Duration,
    /// Of `record`: the 3D scene's draws, and the UI's.
    pub record_scene: std::time::Duration,
    pub record_ui: std::time::Duration,
    /// `vkQueueSubmit`.
    pub submit: std::time::Duration,
    /// Gathering the terrain's multi-draws.
    pub gather: std::time::Duration,
    /// Growing and filling the frame's buffers before its image is acquired.
    pub prepare: std::time::Duration,
}

struct SkyCube {
    buffer: vk::Buffer,
    memory: vk::DeviceMemory,
}

/// Textures and cube maps with their descriptor sets and samplers.
struct Textures {
    list: Vec<texture::Texture>,
    cubemaps: Vec<texture::Texture>,
    /// New textures' contents, copied in at the start of the next frame,
    /// before the rewrites.
    pending_inits: Vec<texture_update::PendingInit>,
    /// Their bytes, for the budget past which they go up at once.
    pending_init_bytes: u64,
    /// Texture regions to rewrite at the start of the next frame.
    pending_updates: Vec<texture_update::PendingUpdate>,
    /// One staging buffer per frame in flight for those rewrites.
    update_staging: Vec<staging::Staging>,
    /// A 1x1 white texture, for untextured quads.
    white: TextureId,
    descriptor_pools: descriptor_pools::DescriptorPools,
    /// Nearest: UI sprites and font (vanilla look).
    nearest_sampler: vk::Sampler,
    /// Nearest within a level, blended between levels: the block atlas.
    mipmap_sampler: vk::Sampler,
    /// Linear: cubemap (vanilla `TextureMetadataSection(blur=true)`).
    linear_sampler: vk::Sampler,
    /// Nearest and wrapping: GUI textures drawn tiled in one quad.
    repeat_sampler: vk::Sampler,
    /// Linear and wrapping: the enchanted glint (`blur: true`).
    linear_repeat_sampler: vk::Sampler,
    /// Freed slots, handed out again by the next uploads.
    free: Vec<TextureId>,
    /// Slots the next uploads replace, in order.
    reuse: std::collections::VecDeque<TextureId>,
    /// The ids of uploads since [`Renderer::track_textures`].
    tracked: Option<Vec<TextureId>>,
    /// Replaced textures and the frame they were last drawn in, destroyed once no frame in
    /// flight uses them.
    retired: Vec<(u64, texture::Texture)>,
}

impl Renderer {
    /// Drawable aspect ratio.
    /// What the GUI's blocks say this frame: the world's clock and camera when there is one.
    pub(crate) fn gui_frame(
        &self,
        ui_size: (f32, f32),
        world: Option<&WorldDraw>,
    ) -> gui_uniforms::GuiFrame {
        let screen = (
            self.swapchain.extent.width as f32,
            self.swapchain.extent.height as f32,
        );
        match world {
            Some(world) => gui_uniforms::GuiFrame {
                gui_size: ui_size,
                screen_size: screen,
                game_time: world.game_time,
                camera: world.eye.to_array(),
            },
            None => gui_uniforms::GuiFrame::without_level(ui_size, screen),
        }
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.swapchain.extent.width as f32 / self.swapchain.extent.height.max(1) as f32
    }

    /// Swapchain size in physical pixels - `Window.getWidth()`/`getHeight()`
    pub fn framebuffer_size(&self) -> (u32, u32) {
        (self.swapchain.extent.width, self.swapchain.extent.height)
    }

    pub fn device_info(&self) -> &DeviceInfo {
        &self.device_info
    }

    /// The largest 2D texture side the GPU takes.
    pub fn max_texture_side(&self) -> u32 {
        self.max_texture_side
    }
}

/// Whether a renderer error is `VK_ERROR_DEVICE_LOST`: the driver gave the
/// device up (a GPU fault or reset), and nothing on it works again.
pub fn is_device_lost(e: &anyhow::Error) -> bool {
    const LOST: vk::Result = vk::Result::ERROR_DEVICE_LOST;
    e.chain().any(|cause| {
        cause.downcast_ref::<vk::Result>() == Some(&LOST)
            || matches!(
                cause.downcast_ref::<majestix_vk::Error>(),
                Some(majestix_vk::Error::Vulkan(LOST))
            )
    })
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: the device is waited idle first, and every handle freed is this renderer's own.
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Some(cache) = self.pipeline_cache.take() {
                cache.close(&self.layer.device);
            }

            self.ui_vertices.destroy();
            self.device.destroy_buffer(self.sky_cube.buffer, None);
            vk_util::free_memory(&self.device, self.sky_cube.memory);
            self.meshes.destroy(&self.device);
            self.quad_meshes.destroy(&self.device);
            self.particle_meshes.destroy(&self.device);
            self.line_meshes.destroy(&self.device);
            self.index_lists.destroy(&self.device);
            self.gpu_timer.destroy(&self.device);
            if let Some(indirect) = &mut self.indirect {
                indirect.destroy(&self.device);
            }
            if let Some(occlusion) = &mut self.occlusion {
                occlusion.destroy(&self.device);
            }
            if let Some(expand) = &mut self.expand {
                expand.destroy(&self.device);
            }
            self.globals.destroy();
            self.gui_uniforms.destroy();
            if let Some(table) = self.quad_table.take() {
                table.destroy(&self.device);
            }

            let retired = self.textures.retired.iter().map(|(_, tex)| tex);
            for tex in self
                .textures
                .list
                .iter()
                .chain(&self.textures.cubemaps)
                .chain(retired)
            {
                if tex.shared {
                    continue;
                }
                self.device.destroy_image_view(tex.view, None);
                self.device.destroy_image(tex.image, None);
                suballoc::release(&self.device, tex.memory);
            }

            let pending = self.capture.pending.take().map(|(_, readback)| readback);
            self.drop_capture(pending);
            self.blur.destroy(&self.device);
            self.destroy_swapchain_resources();
            self.output.destroy();
            // Its ring retires its buffer when dropped, before the frames go.
            #[cfg(feature = "hdr")]
            if let Some(mut stats) = self.hdr_stats.take() {
                stats.destroy();
            }

            self.device
                .destroy_command_pool(self.frames.command_pool, None);
            self.device
                .destroy_sampler(self.textures.nearest_sampler, None);
            self.device
                .destroy_sampler(self.textures.mipmap_sampler, None);
            self.device
                .destroy_sampler(self.textures.linear_sampler, None);
            self.device
                .destroy_sampler(self.textures.repeat_sampler, None);
            self.device
                .destroy_sampler(self.textures.linear_repeat_sampler, None);
            self.pipelines.ui.destroy(&self.device);
            self.pipelines.sky.destroy(&self.device);
            self.pipelines.solid.destroy(&self.device);
            self.pipelines.world.destroy(&self.device);
            self.pipelines.translucent.destroy(&self.device);
            self.pipelines.translucent_terrain.destroy(&self.device);
            if let Some(pass) = &self.pipelines.translucent_terrain_indirect {
                pass.destroy(&self.device);
            }
            self.pipelines.lightning.destroy(&self.device);
            self.pipelines.energy_swirl.destroy(&self.device);
            self.pipelines.scrolled.destroy(&self.device);
            self.pipelines.text.destroy(&self.device);
            self.pipelines.entity_translucent.destroy(&self.device);
            self.pipelines.clouds.destroy(&self.device);
            self.pipelines.weather.destroy(&self.device);
            self.pipelines.celestial.destroy(&self.device);
            self.pipelines.sky_disc.destroy(&self.device);
            self.pipelines.sky_glow.destroy(&self.device);
            self.pipelines.crumbling.destroy(&self.device);
            self.pipelines.water_mask.destroy(&self.device);
            if let Some(pack) = self.pack_outline.take() {
                pack.destroy(&self.device);
            }
            self.pipelines.outline.destroy(&self.device);
            self.pipelines.glint.destroy(&self.device);
            for pass in &self.pipelines.lines {
                pass.destroy(&self.device);
            }
            for pass in self
                .pipelines
                .terrain
                .iter()
                .chain(&self.pipelines.particles)
            {
                pass.destroy(&self.device);
            }
            self.quad_sets.destroy(&self.device);
            self.device
                .destroy_descriptor_set_layout(self.pipelines.layouts.table, None);
            self.device
                .destroy_descriptor_set_layout(self.pipelines.layouts.draws, None);
            self.textures.pending_inits.clear();
            self.textures.pending_updates.clear();
            for staging in &mut self.textures.update_staging {
                staging.destroy(&self.device);
            }
            self.device
                .destroy_descriptor_set_layout(self.pipelines.layout, None);
            self.post.destroy();
            self.textures.descriptor_pools.destroy(&self.device);
            self.pictures.destroy(&self.device);
            for passes in &self.pass_sets {
                passes.destroy(&self.device);
            }
            suballoc::forget(&self.device);
            // The swapchain, then the frames (which destroy what was
            // retired), then the device, all before the surface.
            drop(self.presenter.take());
            drop(self.ring.take());
            std::mem::ManuallyDrop::drop(&mut self.layer);

            self.surface_loader.destroy_surface(self.surface, None);
            if let Some((debug_instance, messenger)) = self.debug.take() {
                debug_instance.destroy_debug_utils_messenger(messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}

/// The shared depth buffer and its view, majestix-vk's; none while there is no swapchain.
#[derive(Default)]
struct DepthImage(Option<(majestix_vk::Image, majestix_vk::ImageView)>);

impl DepthImage {
    /// The image, null without one.
    fn image(&self) -> vk::Image {
        self.0
            .as_ref()
            .map_or(vk::Image::null(), |(image, _)| image.raw())
    }
}
