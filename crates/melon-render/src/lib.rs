//! The renderer, generic over the graphics API ([`Platform`]); its parts
//! bounded by [`OnVulkan`] still call majestix-vk.
//!
//! - `platform`: what an API brings, implemented by `melon-render-vulkan`
//!   and `melon-render-opengl`.
//! - `setup`: bringing the device, passes and pipelines up.
//! - `memory`: meshes, quad table, textures, globals on the GPU.
//! - `cull`: which draws run, gathered, expanded and culled.
//! - `pass`: the scene's passes, the swapchain's targets, pictures.
//! - `pipeline`, `record`: the pipelines and what is drawn with them.
//! - `post`: post chains, the outline, the menu blur.
//! - `hdr`: the HDR output.
//! - `query`: GPU time and shading per pass.
//! - `frame`: what a frame is, its flow on the GPU, captures.
//!
//! Where a shader pack goes (see `notes/renderer.md`): it replaces the
//! world stage (`frame::world`), turns vanilla's parts off through
//! `WorldFeatures`, draws Melon's geometry with its own programs where
//! `world_pipeline` and `terrain_pipeline` pick a category's pipeline
//! (draws push and bind with the bound pipeline's layout), and keeps its
//! buffers to itself, composed into the world stage's main image.

pub mod cull;
mod frame;
pub mod hdr;
mod memory;
mod pack;
mod pass;
mod pipeline;
pub mod platform;
pub mod post;
mod query;
mod record;
mod setup;
#[cfg(test)]
mod vk_check;

pub use frame::capture::FrameCapture;
#[cfg(feature = "hdr")]
pub use frame::capture::HdrCapture;
pub use frame::{PackBiome, PackId, PackPlayer, PackWorld, PlayerState};
use melon_base::gfx::quad;
use melon_base::gfx::{DeviceInfo, TextureId};
use melon_base::gfx::gui_blocks;
use melon_base::gfx::ui::{GuiUniforms, UiPipelines, UiVertices, VERTEX_CAPACITY};
use melon_base::gfx::vulkan::{texture, texture_update, vk_util};
pub use memory::globals::LightGains;
pub use pack::PackBuild;
pub use platform::{OnVulkan, Platform, VulkanStarted};
/// The preludes and sets shader packs are compiled with for this renderer.
pub use pack::prelude::geometry as pack_geometry;
/// A shader pack uniform's value, as the world gives them.
pub use pack::uniforms::Value as PackValue;
pub use pass::picture::{PictureDraw, pixel_projection};
pub use query::gpu_timer::PassStats;
use vk_util::{
    PassStart, choose_surface_format, create_depth_image, create_sampler, find_depth_format,
};

pub use frame::{
    Blending, Blur, CelestialDraw, ChunkDraw, CloudDraw, EntityDraw, Frame, Glint, LineDraw,
    LineStyle, ParticleDraw, QuadCorner, RenderLayer, SceneFrame, SectionCull, SectionDraw,
    SectionRecord, ShadowDraw, Sky, SkyKind, SkyPart, TerrainMesh, WeatherDraw, WorldDraw,
};

use ash::vk;
use majestix_core::desc::{Extent, Format};
use miraculix::cast::Cast;
use numerobis::vulkan::swapchain::PresentMode;

/// The frames recorded ahead of the GPU.
pub const MAX_FRAMES_IN_FLIGHT: usize = 2;

/// A resource pack's replacement for one of vanilla's GUI shaders, compiled to SPIR-V.
pub struct GuiShader {
    pub program: quad::Program,
    pub vert: majestix_vk::Spirv<'static>,
    pub frag: majestix_vk::Spirv<'static>,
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

/// Handle to an uploaded list of [`TranslucentQuad`](melon_world::translucent_quad::TranslucentQuad)s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TranslucentId(pub usize);

/// Handle to an uploaded index list ([`quad_index_list`](melon_world::mesh::quad_index_list)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IndexMeshId(pub usize);

pub struct Renderer<P: OnVulkan> {
    platform: std::marker::PhantomData<fn() -> P>,
    /// majestix-vk's device and queue.
    layer: std::mem::ManuallyDrop<Layer>,
    /// The frames in flight; lent out while a frame is rendered.
    ring: Option<majestix_vk::Frames>,
    /// The swapchain; lent out while a frame is rendered.
    presenter: Option<majestix_vk::Presenter>,
    /// Full HDR's light groups.
    light_gains: memory::globals::LightGains,
    /// Post effect chains.
    post: post::gpu::Post,
    /// The menu background blur.
    blur: post::blur::Blur,
    /// What the pipelines are built with, saved on drop.
    pipeline_cache: Option<pipeline::cache::PipelineCache>,
    device_info: DeviceInfo,

    swapchain: Swapchain,
    pipelines: Pipelines,
    frames: Frames,
    ui_vertices: UiVertices<majestix_vk::Vulkan>,
    /// What the command buffer being recorded has bound and pushed.
    recording: record::Recording,
    /// `maxImageDimension2D`.
    max_texture_side: u32,
    /// `maxPerStageDescriptorSamplers`, or of sampled images if fewer.
    max_stage_samplers: u32,
    /// `maxColorAttachments`.
    max_color_attachments: u32,
    /// `independentBlend` is on: a shader pack's gbuffers can draw.
    independent_blend: bool,
    /// The shader pack in use.
    pack: Option<pack::PackGpu>,
    /// The frame kept while a pack loads.
    freeze: Option<frame::freeze::Frozen>,
    /// GPU time per pass, for F3.
    gpu_timer: query::gpu_timer::GpuTimer,
    /// Vanilla's GUI uniform blocks, for pack shaders, per frame in flight.
    gui_uniforms: GuiUniforms<majestix_vk::Vulkan>,
    /// Pack `rendertype_outline`, when a pack ships it (Lumiere portals).
    pack_outline: Option<post::pack_outline::PackOutline>,
    /// A frame asked for by [`Renderer::request_capture`].
    capture: frame::capture::Capture,
    /// Targets of [`PictureDraw`]s.
    pictures: pass::picture::Pictures,
    /// Meshes, the quad table, textures and globals on the GPU.
    memory: memory::Memory,
    /// Which terrain draws run.
    cull: cull::Cull,
    /// The HDR output.
    hdr: hdr::Hdr,
}

/// majestix-vk's device and queue, dropped by hand in [`Drop`]: after the
/// renderer's own handles; the instance and the surface go with it.
struct Layer {
    queue: majestix_vk::Queue,
    device: majestix_vk::Device,
}

melon_core::bits! {
    /// [`Swapchain`]'s on/off fields.
    enum SwapchainFlag {
        /// `Options.enableVsync`.
        Vsync,
        /// Whether the images can be copied from, which the blur needs.
        CanCopy,
        /// Whether the depth buffer can be read by shaders (a post chain is on).
        DepthSampled,
        /// HDR10 through DXGI, for HDR10+'s metadata (Windows).
        DynamicHdr,
    }
}

/// What is sized with the presenter's swapchain, rebuilt with it.
struct Swapchain {
    /// The window's size, which the next swapchain is made for.
    window: Extent,
    extent: Extent,
    /// The [`SwapchainFlag`]s that are on.
    flags: melon_core::bits::Bits<SwapchainFlag>,
    /// A present mode asked for by name, overriding `vsync` when offered.
    requested: Option<PresentMode>,
    /// What the current swapchain presents with.
    present_mode: PresentMode,
    /// The presenter's images.
    images: Vec<majestix_vk::Texture>,
    /// The scene's.
    format: Format,
    depth_format: Format,
    /// One depth buffer shared by every target; none without a swapchain.
    depth: Option<majestix_vk::Texture>,
    /// Per image, what the frame draws into: the presenter's own, or the HDR
    /// output's scene image. A colour target from the frame's first pass on;
    /// the presenter's goes to be shown once everything is recorded.
    mains: Vec<majestix_vk::Texture>,
    /// Per image, what the scene's passes draw into.
    targets: Vec<majestix_vk::RenderTarget>,
    /// The HDR output's UI layer and the depth buffer; `None` without it.
    ui_target: Option<majestix_vk::RenderTarget>,
    /// The outputs asked of the presenter, best first.
    outputs: Vec<numerobis::vulkan::swapchain::Output>,
}

impl Swapchain {
    /// What the scene's pipelines draw into.
    fn formats(&self) -> pipeline::Formats {
        pipeline::Formats {
            color: self.format,
            depth: Some(self.depth_format),
        }
    }

    /// [`Self::extent`], for what is still made by hand.
    fn raw_extent(&self) -> vk::Extent2D {
        vk_util::raw_extent(self.extent)
    }
}

/// The pipelines, all sharing one descriptor set layout.
struct Pipelines {
    /// The texture set's (set 0).
    layout: majestix_vk::DescriptorSetLayout,
    /// The UI's, one per blend mode ([`quad::BlendMode`]), and a resource pack's replacements.
    ui: UiPipelines<majestix_vk::Vulkan>,
    sky: pipeline::Pass,
    /// A shader pack's last image, or the frame kept while one loads.
    compose: pipeline::Pass,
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
    /// The same from compact quads (`translucent.vert`); `None` without
    /// multi-draws, or when turned off.
    translucent_compact: Option<pipeline::Pass>,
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
    /// Terrain from [`TerrainQuad`](melon_world::mesh::TerrainQuad)s.
    terrain: [pipeline::Pass; 2],
    /// [`ParticleQuad`](melon_world::particle::mesh::ParticleQuad)s: cut out, then blended.
    particles: [pipeline::Pass; 2],
}

/// The frames in flight.
struct Frames {
    /// Which frame in flight is being recorded.
    current: usize,
    /// Where the last [`Renderer::render`] waited.
    last_waits: FrameWaits,
    /// The post chains the last world frame ran, the entity outline's left
    /// out (`GameRenderer.getAppliedPostEffects`).
    applied_post_effects: Vec<String>,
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
    /// Per frame slot, the bytes of those inits and rewrites.
    update_staging: majestix_vk::Staging,
    /// A 1x1 white texture, for untextured quads.
    white: TextureId,
    /// Nearest: UI sprites and font (vanilla look).
    nearest_sampler: majestix_vk::Sampler,
    /// Nearest within a level, blended between levels: the block atlas.
    mipmap_sampler: majestix_vk::Sampler,
    /// Linear: cubemap (vanilla `TextureMetadataSection(blur=true)`).
    linear_sampler: majestix_vk::Sampler,
    /// Nearest and wrapping: GUI textures drawn tiled in one quad.
    repeat_sampler: majestix_vk::Sampler,
    /// Linear and wrapping: the enchanted glint (`blur: true`).
    linear_repeat_sampler: majestix_vk::Sampler,
    /// Freed slots, handed out again by the next uploads.
    free: Vec<TextureId>,
    /// Slots the next uploads replace, in order.
    reuse: std::collections::VecDeque<TextureId>,
    /// The ids of uploads since [`Renderer::track_textures`].
    tracked: Option<Vec<TextureId>>,
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Drawable aspect ratio.
    /// What the GUI's blocks say this frame: the world's clock and camera when there is one.
    pub(crate) fn gui_frame(
        &self,
        ui_size: (f32, f32),
        world: Option<&WorldDraw>,
    ) -> gui_blocks::GuiFrame {
        let screen = (
            self.swapchain.extent.width.nearest_as::<f32>(),
            self.swapchain.extent.height.nearest_as::<f32>(),
        );
        match world {
            Some(world) => gui_blocks::GuiFrame {
                gui_size: ui_size,
                screen_size: screen,
                game_time: world.game_time,
                camera: world.eye.to_array(),
            },
            None => gui_blocks::GuiFrame::without_level(ui_size, screen),
        }
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.swapchain.extent.width.nearest_as::<f32>()
            / self.swapchain.extent.height.max(1).nearest_as::<f32>()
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
#[must_use]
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

impl<P: OnVulkan> Drop for Renderer<P> {
    fn drop(&mut self) {
        let _ = self.layer.device.wait_idle();
        if let Some(cache) = self.pipeline_cache.take() {
            cache.close(&self.layer.device);
        }
        self.gpu_timer.destroy();
        self.memory.globals.destroy();
        // The textures, pipelines, passes, set layouts and staging buffers
        // are the layer's: they go with the device.
        let pending = self.capture.pending.take().map(|(_, readback)| readback);
        #[cfg(feature = "hdr")]
        self.drop_capture(pending);
        #[cfg(not(feature = "hdr"))]
        drop(pending);
        self.blur.destroy();
        self.thaw();
        if let Some(mut pack) = self.pack.take() {
            pack.destroy();
        }
        self.destroy_swapchain_resources();
        self.hdr.output.destroy();
        // Its ring retires its buffer when dropped, before the frames go.
        #[cfg(feature = "hdr")]
        if let Some(mut stats) = self.hdr.stats.take() {
            stats.destroy();
        }
        if let Some(pack) = self.pack_outline.take() {
            pack.destroy();
        }
        self.memory.textures.pending_inits.clear();
        self.memory.textures.pending_updates.clear();
        self.post.destroy();
        // The swapchain, then the frames (which destroy what was retired),
        // then the device, which takes the surface and the instance along.
        drop(self.presenter.take());
        drop(self.ring.take());
        // SAFETY: taken once, here, and not used after.
        unsafe { std::mem::ManuallyDrop::drop(&mut self.layer) };
    }
}
