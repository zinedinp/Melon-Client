//! The renderer, generic over the graphics API ([`Platform`]): it records
//! through majestix-core's traits; what only one API has is the platform's.
//!
//! - `platform`: what an API brings, implemented by `melon-render-vulkan`
//!   and `melon-render-opengl`.
//! - `shaders`: Melon's shaders by name; the platform gives their code.
//! - `setup`: bringing the device, passes and pipelines up.
//! - `memory`: meshes, quad table, textures, globals on the GPU.
//! - `cull`: which draws run, gathered, expanded and culled.
//! - `pass`: the scene's passes, the swapchain's targets, pictures.
//! - `pipeline`, `record`: the pipelines and what is drawn with them.
//! - `post`: post chains, the outline, the menu blur.
//! - `aa`: anti-aliasing, majestix-aa's techniques in the frame.
//! - `output`: the way to the window, the platform's: Vulkan's HDR output.
//! - `hdr`: what the HDR output is asked to do and reports.
//! - `query`: GPU time and shading per pass.
//! - `frame`: what a frame is, its flow on the GPU, captures.
//!
//! Where a shader pack goes: it replaces the
//! world stage (`frame::world`), turns vanilla's parts off through
//! `WorldFeatures`, draws Melon's geometry with its own programs where
//! `world_pipeline` and `terrain_pipeline` pick a category's pipeline
//! (draws push and bind with the bound pipeline's layout), and keeps its
//! buffers to itself, composed into the world stage's main image.

pub mod aa;
pub mod cull;
mod frame;
pub mod hdr;
mod memory;
pub mod output;
mod pack;
mod pass;
mod pipeline;
pub mod platform;
pub mod post;
pub mod query;
mod record;
mod resources;
mod setup;
pub mod shaders;
#[cfg(test)]
mod vk_check;

pub use frame::capture::{FrameCapture, HdrCapture};
pub use frame::{PackBiome, PackId, PackPlayer, PackWorld, PlayerState};
use melon_base::gfx::gui_blocks;
use melon_base::gfx::quad;
use melon_base::gfx::ui::{GuiUniforms, UiPipelines, UiVertices, VERTEX_CAPACITY};
use melon_base::gfx::{DeviceInfo, TextureId};
pub use memory::globals::LightGains;
pub use pack::PackBuild;
/// The preludes and sets shader packs are compiled with for this renderer.
pub use pack::prelude::geometry as pack_geometry;
/// A shader pack uniform's value, as the world gives them.
pub use pack::uniforms::Value as PackValue;
use pass::PassStart;
pub use pass::picture::{PictureDraw, pixel_projection};
pub use platform::{Platform, Started};
pub use query::PassStats;
pub use resources::Resources;

pub use frame::{
    Blending, Blur, CelestialDraw, ChunkDraw, CloudDraw, EntityDraw, Frame, Glint, ImprovedFog,
    LineDraw, LineStyle, ParticleDraw, QuadCorner, RenderLayer, SceneFrame, SectionCull,
    SectionDraw, SectionRecord, ShadowCulling, ShadowDraw, Sky, SkyKind, SkyOccluder, SkyPart,
    TerrainMesh, WeatherDraw, WorldDraw,
};

use majestix_core::backend::Backend;
use majestix_core::desc::{Extent, Format};
use miraculix::cast::Cast;
use output::PresentMode;

/// The frames recorded ahead of the GPU.
pub const MAX_FRAMES_IN_FLIGHT: usize = 2;

/// Bytes of the largest mesh block: one buffer the terrain shader reads
/// (a mesh past it gets one its size).
pub const MESH_BLOCK_BYTES: u64 = 64 << 20;

/// `P`'s backend types, as the renderer's methods name them.
type Be<P> = <P as Platform>::B;
type RecOf<'a, P> = <Be<P> as Backend>::Recording<'a>;
type PassOf<'r, 'a, P> = <Be<P> as Backend>::InPass<'r, 'a>;
type GpuFrameOf<'a, P> = <Be<P> as Backend>::Frame<'a>;
type TexOf<P> = <Be<P> as Backend>::Texture;
type SetOf<P> = <Be<P> as Backend>::BindSet;
type BufOf<P> = <Be<P> as Backend>::Buffer;
type TargetOf<P> = <Be<P> as Backend>::Target;
type PipeOf<P> = <Be<P> as Backend>::Pipeline;

/// A resource pack's replacement for one of vanilla's GUI shaders, compiled
/// for the platform.
pub struct GuiShader<B: Backend> {
    pub program: quad::Program,
    pub vert: Box<B::ShaderCode>,
    pub frag: Box<B::ShaderCode>,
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

pub struct Renderer<P: Platform> {
    /// Dropped by hand in [`Drop`], after the renderer's own handles; the
    /// instance and the surface go with it.
    device: std::mem::ManuallyDrop<<P::B as Backend>::Device>,
    /// The frames in flight; lent out while a frame is rendered.
    ring: Option<<P::B as Backend>::Frames>,
    /// The swapchain; lent out while a frame is rendered.
    presenter: Option<<P::B as Backend>::Presenter>,
    /// Full HDR's light groups.
    light_gains: memory::globals::LightGains,
    /// Post effect chains.
    post: post::gpu::Post<P::B>,
    /// The menu background blur.
    blur: post::blur::Blur<P::B>,
    /// Anti-aliasing.
    aa: aa::Aa<P::B>,
    device_info: DeviceInfo,

    swapchain: Swapchain<P::B>,
    pipelines: Pipelines<P::B>,
    /// The same for a scene of several samples a texel, by their count:
    /// made when multisampling first asks for it (`setup::pipelines`).
    multisampled: Vec<(u32, Pipelines<P::B>)>,
    frames: Frames,
    ui_vertices: UiVertices<P::B>,
    /// What the command buffer being recorded has bound and pushed.
    recording: record::Recording<P::B>,
    /// `maxImageDimension2D`.
    max_texture_side: u32,
    /// `maxPerStageDescriptorSamplers`, or of sampled images if fewer.
    max_stage_samplers: u32,
    /// `maxColorAttachments`.
    max_color_attachments: u32,
    /// `independentBlend` is on: a shader pack's gbuffers can draw.
    independent_blend: bool,
    /// The shader pack in use.
    pack: Option<pack::PackGpu<P::B>>,
    /// The frame kept while a pack loads.
    freeze: Option<frame::freeze::Frozen<P::B>>,
    /// GPU time per pass, for F3.
    gpu_timer: P::Timer,
    /// Vanilla's GUI uniform blocks, for pack shaders, per frame in flight.
    gui_uniforms: GuiUniforms<P::B>,
    /// Pack `rendertype_outline`, when a pack ships it (Lumiere portals).
    pack_outline: Option<post::pack_outline::PackOutline<P::B>>,
    /// A frame asked for by [`Renderer::request_capture`].
    capture: frame::capture::Capture<P::B, output::ShotOf<P>>,
    /// Targets of [`PictureDraw`]s.
    pictures: pass::picture::Pictures<P::B>,
    /// Meshes, the quad table, textures and globals on the GPU.
    memory: memory::Memory<P::B>,
    /// Which terrain draws run.
    cull: cull::Cull<P::B>,
    /// The sky, clouds and water mask targets the terrain reads.
    inputs: pass::inputs::Inputs<P::B>,
    /// Improved Transparency's targets.
    oit: pass::oit::Oit<P::B>,
    /// The way to the window: the HDR output.
    output: P::Output,
    /// The platform's own, dropped after the device.
    kept: P::Kept,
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
    }
}

/// What is sized with the presenter's swapchain, rebuilt with it.
struct Swapchain<B: Backend> {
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
    images: Vec<B::Texture>,
    /// The scene's.
    format: Format,
    depth_format: Format,
    /// One depth buffer shared by every target; none without a swapchain.
    depth: Option<B::Texture>,
    /// Per image, what the frame draws into: the presenter's own, or the
    /// output's scene layer. A colour target from the frame's first pass on;
    /// the presenter's goes to be shown once everything is recorded.
    mains: Vec<B::Texture>,
    /// Per image, what the scene's passes draw into.
    targets: Vec<B::Target>,
    /// The output's UI layer, and it with the depth buffer as a target;
    /// `None` without an output pass.
    ui_layer: Option<(B::Texture, B::Target)>,
}

impl<B: Backend> Swapchain<B> {
    /// What the scene's pipelines draw into.
    fn formats(&self) -> pipeline::Formats {
        pipeline::Formats {
            color: self.format,
            depth: Some(self.depth_format),
            samples: 1,
        }
    }
}

/// The built-in pipelines.
struct Pipelines<B: majestix_core::backend::Backend> {
    /// The UI's, one per blend mode ([`quad::BlendMode`]), and a resource pack's replacements.
    ui: UiPipelines<B>,
    sky: B::Pipeline,
    /// A shader pack's last image, or the frame kept while one loads.
    compose: B::Pipeline,
    /// [`pipeline::world`] without `discard`, for fully opaque terrain.
    solid: B::Pipeline,
    /// Terrain with holes, and entities.
    world: B::Pipeline,
    /// [`pipeline::world`]'s blended variant, for blob shadows and other overlays.
    translucent: B::Pipeline,
    /// The blended variant that writes depth, for translucent terrain.
    translucent_terrain: B::Pipeline,
    /// Its variant for the gathered draws (`cull::indirect`).
    translucent_terrain_indirect: Option<B::Pipeline>,
    /// The same from compact quads (`translucent.vert`); `None` without
    /// multi-draws, or when turned off.
    translucent_compact: Option<B::Pipeline>,
    /// Added on: lightning bolts.
    lightning: B::Pipeline,
    /// Slid and added on: charged creepers, the wither's armor.
    energy_swirl: B::Pipeline,
    /// Slid and blended: the breeze's wind.
    scrolled: B::Pipeline,
    /// Slid and added on, unfogged: the world border.
    world_border: B::Pipeline,
    /// Text displays: blended, depth written.
    text: B::Pipeline,
    /// See-through models: blended, depth written, not offset.
    entity_translucent: B::Pipeline,
    /// Fancy clouds: blended, no back-face cull.
    clouds: B::Pipeline,
    /// Rain and snow: blended, no cull.
    weather: B::Pipeline,
    /// Sun, moon and stars (`RenderPipelines.CELESTIAL`).
    celestial: B::Pipeline,
    /// The fog's colour over the sky below the horizon (`SkyElement.SKY_OCCLUDER`).
    occluder: B::Pipeline,
    /// Improved Fog's sky laid behind the terrain (`RenderPipelines.BLIT_SKY`).
    blit_sky: B::Pipeline,
    /// The clouds' own target laid into the scene (`blitClouds`).
    blit_clouds: B::Pipeline,
    /// The sky's colour, faded into the fog (`RenderPipelines.SKY`).
    sky_disc: B::Pipeline,
    /// Dusk's glow and the end's sky: blended, no fog.
    sky_glow: B::Pipeline,
    /// Block cracks, multiplied onto the block (`RenderPipelines.CRUMBLING`).
    crumbling: B::Pipeline,
    /// The boat's water patch into the water mask (R32F, blended `MAX`);
    /// `None` where the device can't draw that.
    water_mask: Option<B::Pipeline>,
    /// Glowing entities' flat colour, into the entity outline target.
    outline: B::Pipeline,
    /// Enchantment glint overlay.
    glint: B::Pipeline,
    /// The block outline and the gizmos: [`LineStyle`]'s pipelines, `LINES`,
    /// `LINES_DEPTH_BIAS`, `LINES_TRANSLUCENT` and
    /// `LINES_TRANSLUCENT_NO_DEPTH_WRITE`.
    lines: [B::Pipeline; 4],
    /// Terrain from [`TerrainQuad`](melon_world::mesh::TerrainQuad)s.
    terrain: [B::Pipeline; 2],
    /// [`ParticleQuad`](melon_world::particle::mesh::ParticleQuad)s: cut out, then blended.
    particles: [B::Pipeline; 2],
    /// Improved Transparency's (`pass::oit`); `None` where the platform or
    /// the device doesn't draw it.
    oit: Option<pipeline::oit::OitPipelines<B>>,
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
    /// Frames in a row without an image to draw into (minimized).
    hidden: u32,
    /// When memory was last given back.
    trimmed: Option<std::time::Instant>,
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
struct Textures<B: Backend> {
    list: Vec<melon_base::gfx::texture::Texture<B>>,
    cubemaps: Vec<melon_base::gfx::texture::Texture<B>>,
    /// New textures' contents, copied in at the start of the next frame,
    /// before the rewrites.
    pending_inits: Vec<melon_base::gfx::texture_update::PendingInit<B>>,
    /// Their bytes, for the budget past which they go up at once.
    pending_init_bytes: u64,
    /// Texture regions to rewrite at the start of the next frame.
    pending_updates: Vec<melon_base::gfx::texture_update::PendingUpdate<B>>,
    /// Per frame slot, the bytes of those inits and rewrites.
    update_staging: B::Staging,
    /// A 1x1 white texture, for untextured quads.
    white: TextureId,
    /// Nearest: UI sprites and font (vanilla look).
    nearest_sampler: B::Sampler,
    /// Nearest within a level, blended between levels: the block atlas.
    mipmap_sampler: B::Sampler,
    /// Linear: cubemap (vanilla `TextureMetadataSection(blur=true)`).
    linear_sampler: B::Sampler,
    /// Nearest and wrapping: GUI textures drawn tiled in one quad.
    repeat_sampler: B::Sampler,
    /// Linear and wrapping: the enchanted glint (`blur: true`).
    linear_repeat_sampler: B::Sampler,
    /// Freed slots, handed out again by the next uploads.
    free: Vec<TextureId>,
    /// Slots the next uploads replace, in order.
    reuse: std::collections::VecDeque<TextureId>,
    /// The ids of uploads since [`Renderer::track_textures`].
    tracked: Option<Vec<TextureId>>,
}

impl<P: crate::Platform> Renderer<P> {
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

    /// Whether a renderer error says the device is lost for good.
    #[must_use]
    pub fn is_device_lost(e: &anyhow::Error) -> bool {
        P::device_lost(e)
    }

    /// Whether a renderer error says GPU or host memory ran out.
    #[must_use]
    pub fn is_out_of_memory(e: &anyhow::Error) -> bool {
        P::out_of_memory(e)
    }
}

impl<P: Platform> Drop for Renderer<P> {
    fn drop(&mut self) {
        use crate::query::Timer as _;
        use majestix_core::backend::Device as _;
        let _ = self.device.wait_idle();
        P::close(&mut self.kept, &self.device);
        self.gpu_timer.destroy();
        self.memory.globals.destroy();
        // The textures, pipelines, passes, set layouts and staging buffers
        // are the device's: they go with it.
        // An HDR shot retires its image as it drops.
        drop(self.capture.pending.take());
        self.blur.destroy();
        self.inputs.release(&self.device);
        self.oit.release(&self.device);
        self.thaw();
        if let Some(mut pack) = self.pack.take() {
            pack.destroy();
        }
        self.destroy_swapchain_resources();
        crate::output::Output::destroy(&mut self.output);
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
        unsafe { std::mem::ManuallyDrop::drop(&mut self.device) };
    }
}
