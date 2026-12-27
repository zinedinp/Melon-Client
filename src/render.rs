//! The renderer on the graphics API the client picked: one `match` per
//! call into [`melon_render::Renderer`] on that API's platform.

use std::sync::Arc;
use std::time::Duration;

use image::RgbaImage;
use melon_base::gfx::renderer2d::Api;
use melon_base::gfx::{DeviceInfo, TextureId};
#[cfg(feature = "hdr")]
use melon_render::HdrCapture;
use melon_render::hdr::output::{ActiveOutput, HdrPattern, OutputSettings, SurfaceInfo};
use melon_render::output::PresentMode;
use melon_render::{
    Frame, FrameCapture, FrameWaits, IndexMeshId, LineMeshId, MeshId, PackBuild, ParticleMeshId,
    QuadMeshId, Resources, SectionRecord,
};
use melon_render_vulkan::VulkanPlatform;
use melon_shaderpack::ir::CompiledPack;
use melon_world::fluid::FluidSprites;
use melon_world::mesh::{LineSegment, TerrainQuad, WorldVertex};
use melon_world::particle::mesh::ParticleQuad;
use melon_world::translucent_quad::TranslucentQuad;

/// The renderer on Vulkan, Direct3D 12 or 11, or OpenGL.
pub enum ActiveRenderer {
    Vulkan(Box<melon_render::Renderer<VulkanPlatform>>),
    #[cfg(all(windows, feature = "directx12"))]
    DirectX12(Box<melon_render::Renderer<melon_render_dx12::DxPlatform>>),
    #[cfg(all(windows, feature = "directx11"))]
    DirectX11(Box<melon_render::Renderer<melon_render_dx11::DxPlatform>>),
    #[cfg(feature = "opengl")]
    OpenGl(Box<melon_render::Renderer<melon_render_opengl::GlPlatform>>),
}

/// `$body` with `$r` the renderer on the active API.
macro_rules! each {
    ($self:expr, $r:ident => $body:expr) => {
        match $self {
            $crate::render::ActiveRenderer::Vulkan($r) => $body,
            #[cfg(all(windows, feature = "directx12"))]
            $crate::render::ActiveRenderer::DirectX12($r) => $body,
            #[cfg(all(windows, feature = "directx11"))]
            $crate::render::ActiveRenderer::DirectX11($r) => $body,
            #[cfg(feature = "opengl")]
            $crate::render::ActiveRenderer::OpenGl($r) => $body,
        }
    };
}
pub(crate) use each;

impl ActiveRenderer {
    /// The APIs of this build, in the order a start without `--api` tries
    /// them.
    pub const APIS: &'static [Api] = &[
        Api::Vulkan,
        #[cfg(all(windows, feature = "directx12"))]
        Api::DirectX12,
        #[cfg(all(windows, feature = "directx11"))]
        Api::DirectX11,
        #[cfg(feature = "opengl")]
        Api::OpenGl,
    ];

    /// The renderer for `window` on `api`; without one, on the first of
    /// [`APIS`](Self::APIS) that comes up.
    ///
    /// # Errors
    ///
    /// When `api` isn't in this build, or no device on it (on any, unasked)
    /// can draw into the window.
    pub fn new(
        window: &winit::window::Window,
        api: Option<Api>,
        enable_validation: bool,
        hdr_scene: bool,
    ) -> anyhow::Result<Self> {
        if let Some(api) = api {
            return Self::on(window, api, enable_validation, hdr_scene);
        }
        let mut failed = Vec::new();
        for &api in Self::APIS {
            match Self::on(window, api, enable_validation, hdr_scene) {
                Ok(renderer) => {
                    if !failed.is_empty() {
                        melon_base::warn!(
                            "renderer: {} instead ({})",
                            api.name(),
                            failed.join("; ")
                        );
                    }
                    return Ok(renderer);
                }
                Err(e) => {
                    melon_base::warn!("renderer: {} doesn't come up: {e:#}", api.name());
                    failed.push(format!("{}: {e:#}", api.name()));
                }
            }
        }
        anyhow::bail!("no graphics API comes up ({})", failed.join("; "))
    }

    /// The renderer for `window` on `api`.
    fn on(
        window: &winit::window::Window,
        api: Api,
        enable_validation: bool,
        hdr_scene: bool,
    ) -> anyhow::Result<Self> {
        Ok(match api {
            Api::Vulkan => Self::Vulkan(Box::new(melon_render::Renderer::new(
                window,
                enable_validation,
                hdr_scene,
            )?)),
            #[cfg(feature = "opengl")]
            Api::OpenGl => Self::OpenGl(Box::new(melon_render::Renderer::new(
                window,
                enable_validation,
                hdr_scene,
            )?)),
            #[cfg(all(windows, feature = "directx12"))]
            Api::DirectX12 => Self::DirectX12(Box::new(melon_render::Renderer::new(
                window,
                enable_validation,
                hdr_scene,
            )?)),
            #[cfg(all(windows, feature = "directx11"))]
            Api::DirectX11 => Self::DirectX11(Box::new(melon_render::Renderer::new(
                window,
                enable_validation,
                hdr_scene,
            )?)),
            #[cfg(not(all(windows, feature = "directx12")))]
            Api::DirectX12 => anyhow::bail!("DirectX 12 isn't in this build (feature `directx12`)"),
            #[cfg(not(all(windows, feature = "directx11")))]
            Api::DirectX11 => anyhow::bail!("DirectX 11 isn't in this build (feature `directx11`)"),
            #[cfg(not(feature = "opengl"))]
            Api::OpenGl => anyhow::bail!("OpenGL isn't in this build (feature `opengl`)"),
        })
    }

    /// The API it draws with.
    #[must_use]
    pub fn api(&self) -> Api {
        match self {
            Self::Vulkan(_) => Api::Vulkan,
            #[cfg(all(windows, feature = "directx12"))]
            Self::DirectX12(_) => Api::DirectX12,
            #[cfg(all(windows, feature = "directx11"))]
            Self::DirectX11(_) => Api::DirectX11,
            #[cfg(feature = "opengl")]
            Self::OpenGl(_) => Api::OpenGl,
        }
    }

    /// `e` says the device is gone, on any API of this build.
    #[must_use]
    pub fn is_device_lost(e: &anyhow::Error) -> bool {
        let lost = melon_render::Renderer::<VulkanPlatform>::is_device_lost(e);
        #[cfg(all(windows, feature = "directx12"))]
        let lost =
            lost || melon_render::Renderer::<melon_render_dx12::DxPlatform>::is_device_lost(e);
        #[cfg(all(windows, feature = "directx11"))]
        let lost =
            lost || melon_render::Renderer::<melon_render_dx11::DxPlatform>::is_device_lost(e);
        #[cfg(feature = "opengl")]
        let lost =
            lost || melon_render::Renderer::<melon_render_opengl::GlPlatform>::is_device_lost(e);
        lost
    }

    /// `e` says GPU or host memory ran out, on any API of this build.
    #[must_use]
    pub fn is_out_of_memory(e: &anyhow::Error) -> bool {
        let out = melon_render::Renderer::<VulkanPlatform>::is_out_of_memory(e);
        #[cfg(all(windows, feature = "directx12"))]
        let out =
            out || melon_render::Renderer::<melon_render_dx12::DxPlatform>::is_out_of_memory(e);
        #[cfg(all(windows, feature = "directx11"))]
        let out =
            out || melon_render::Renderer::<melon_render_dx11::DxPlatform>::is_out_of_memory(e);
        #[cfg(feature = "opengl")]
        let out =
            out || melon_render::Renderer::<melon_render_opengl::GlPlatform>::is_out_of_memory(e);
        out
    }
}

/// Each `fn` once: a method that hands the call to the active renderer.
macro_rules! forward {
    () => {};
    ($(#[$attr:meta])* fn $name:ident(&mut self $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)?; $($rest:tt)*) => {
        impl ActiveRenderer {
            #[doc = concat!("[`melon_render::Renderer::", stringify!($name), "`].")]
            $(#[$attr])*
            pub fn $name(&mut self $(, $arg: $ty)*) $(-> $ret)? {
                each!(self, r => r.$name($($arg),*))
            }
        }
        forward! { $($rest)* }
    };
    ($(#[$attr:meta])* fn $name:ident(&self $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)?; $($rest:tt)*) => {
        impl ActiveRenderer {
            #[doc = concat!("[`melon_render::Renderer::", stringify!($name), "`].")]
            $(#[$attr])*
            pub fn $name(&self $(, $arg: $ty)*) $(-> $ret)? {
                each!(self, r => r.$name($($arg),*))
            }
        }
        forward! { $($rest)* }
    };
}

forward! {
    fn applied_post_effects(&self) -> &[String];
    fn aspect_ratio(&self) -> f32;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn asset_texture(&mut self, assets: &melon_assets::assets::Assets, identifier: &str) -> anyhow::Result<TextureId>;
    fn begin_texture_reuse(&mut self, ids: Vec<TextureId>);
    fn bind_gui_glint(&mut self, glint: &RgbaImage);
    fn block_gain(&self) -> f32;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn build_shader_pack(&mut self, budget: Duration) -> anyhow::Result<PackBuild>;
    fn capture_pending(&self) -> bool;
    fn compact_translucent(&self) -> bool;
    fn count_shading(&mut self, every: u32);
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn create_picture(&mut self, width: u32, height: u32) -> anyhow::Result<TextureId>;
    fn current_output(&self) -> Option<ActiveOutput>;
    fn device_info(&self) -> &DeviceInfo;
    fn dynamic_hdr_error(&self) -> Option<&str>;
    fn end_texture_reuse(&mut self, free: bool) -> Vec<TextureId>;
    fn expands_terrain(&self) -> bool;
    fn framebuffer_size(&self) -> (u32, u32);
    fn free_indices(&mut self, list: IndexMeshId);
    fn free_lines(&mut self, lines: LineMeshId);
    fn free_mesh(&mut self, mesh: MeshId);
    fn free_particles(&mut self, quads: ParticleMeshId);
    fn free_quads(&mut self, quads: QuadMeshId);
    fn free_texture(&mut self, id: TextureId);
    fn free_translucent(&mut self, quads: melon_render::TranslucentId);
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn freeze(&mut self) -> anyhow::Result<bool>;
    fn gpu_last_frame(&self) -> (f32, &[(&'static str, f32)]);
    fn gpu_last_stats(&self) -> (u64, &[(&'static str, melon_render::query::PassStats)]);
    fn gpu_profile(&self) -> Vec<String>;
    fn gpu_smoothed(&self) -> Option<(f32, &[(&'static str, f32)])>;
    fn last_waits(&self) -> FrameWaits;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn load_texture_linear_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn load_texture_mipmapped(&mut self, rgba: &RgbaImage, mips: &[RgbaImage]) -> anyhow::Result<TextureId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn load_texture_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId>;
    fn max_texture_side(&self) -> u32;
    fn mesh_memory(&self) -> (u64, u64);
    fn pack_blocks(&self) -> Option<Arc<melon_world::terrain::PackBlocks>>;
    fn pack_clouds(&self) -> Option<melon_shaderpack::ir::Clouds>;
    fn pack_draws_world(&self) -> bool;
    fn pack_features(&self) -> &'static [&'static str];
    fn pack_shadow_culling(&self, eye: glam::DVec3, sun_angle: f32) -> Option<melon_render::ShadowCulling>;
    fn pack_switches(&self) -> Option<melon_shaderpack::ir::Switches>;
    fn picture_size(&self, id: TextureId) -> Option<(u32, u32)>;
    fn present_mode_name(&self) -> &'static str;
    fn quad_block(&self, quads: QuadMeshId) -> Option<u16>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn render(&mut self, frame: &Frame<'_>) -> anyhow::Result<()>;
    fn requery_surface(&mut self);
    fn set_antialiasing(&mut self, method: melon_render::aa::Method);
    fn request_capture(&mut self);
    fn resize(&mut self, width: u32, height: u32);
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn set_fluid_sprites(&mut self, sprites: &FluidSprites) -> anyhow::Result<()>;
    fn set_hdr_pattern(&mut self, pattern: Option<HdrPattern>);
    fn set_light_gains(&mut self, gains: melon_render::LightGains);
    fn set_output(&mut self, settings: OutputSettings);
    fn set_pack_dimension(&mut self, id: &str);
    fn set_present(&mut self, vsync: bool, requested: Option<PresentMode>);
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn set_quad_table(&mut self, corners: &[WorldVertex]) -> anyhow::Result<()>;
    fn set_section_record(&mut self, slot: u32, record: &SectionRecord);
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn set_shader_pack(&mut self, pack: Option<Arc<CompiledPack>>) -> anyhow::Result<()>;
    fn surface_info(&self) -> &SurfaceInfo;
    fn take_capture(&mut self) -> Option<FrameCapture>;
    #[cfg(feature = "hdr")]
    fn take_capture_hdr(&mut self) -> Option<HdrCapture>;
    fn take_tracked(&mut self) -> (Vec<TextureId>, Vec<MeshId>);
    fn thaw(&mut self);
    fn track_textures(&mut self);
    fn update_texture(&mut self, texture: TextureId, level: u32, x: u32, y: u32, pixels: RgbaImage);
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn upload_indices(&mut self, list: &[u32]) -> anyhow::Result<IndexMeshId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn upload_lines(&mut self, lines: &[LineSegment]) -> anyhow::Result<LineMeshId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn upload_mesh(&mut self, vertices: &[WorldVertex]) -> anyhow::Result<MeshId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn upload_particles(&mut self, quads: &[ParticleQuad]) -> anyhow::Result<ParticleMeshId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn upload_quads(&mut self, quads: &[TerrainQuad]) -> anyhow::Result<QuadMeshId>;
    ///
    /// # Errors
    ///
    /// As the renderer's.
    fn upload_translucent(&mut self, quads: &[TranslucentQuad]) -> anyhow::Result<melon_render::TranslucentId>;
    fn vram(&self) -> Option<(u64, u64)>;
    fn white_texture(&self) -> TextureId;
}

impl Resources for ActiveRenderer {
    fn white_texture(&self) -> TextureId {
        each!(self, r => r.white_texture())
    }

    fn asset_texture(
        &mut self,
        assets: &melon_assets::assets::Assets,
        identifier: &str,
    ) -> anyhow::Result<TextureId> {
        each!(self, r => r.asset_texture(assets, identifier))
    }

    fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        each!(self, r => r.load_texture(rgba))
    }

    fn load_texture_linear(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        each!(self, r => r.load_texture_linear(rgba))
    }

    fn load_texture_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        each!(self, r => r.load_texture_tiled(rgba))
    }

    fn update_texture(
        &mut self,
        texture: TextureId,
        level: u32,
        x: u32,
        y: u32,
        pixels: RgbaImage,
    ) {
        each!(self, r => r.update_texture(texture, level, x, y, pixels));
    }

    fn free_texture(&mut self, id: TextureId) {
        each!(self, r => r.free_texture(id));
    }

    fn load_cubemap(&mut self, faces: &[RgbaImage; 6]) -> anyhow::Result<melon_render::CubeMapId> {
        each!(self, r => r.load_cubemap(faces))
    }

    fn free_cubemap(&mut self, id: melon_render::CubeMapId) {
        each!(self, r => r.free_cubemap(id));
    }
}
