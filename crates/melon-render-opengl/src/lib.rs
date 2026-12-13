//! The Melon renderer on OpenGL: [`GlPlatform`] makes the context on the
//! window (WGL then EGL on Windows, EGL elsewhere, CGL on macOS; GL 4.6,
//! then 3.3 core) and majestix-gl's device in it.
//!
//! The renderer draws the GL floor's paths: Melon's shaders as GLSL 330
//! (`build.rs`), the terrain read from buffer textures, its draws gathered
//! as on Vulkan (`cull::indirect`), no compute. They are multi-draws where
//! the context has them with `gl_BaseInstance` (GL 4.6, or 4.3 with
//! `GL_ARB_shader_draw_parameters`), one draw each otherwise. The rest of
//! the fast path (storage buffers, compute from GL 4.3), GLES and the
//! packs' shaders come later.

mod glsl;
mod timer;

use std::cell::Cell;

use majestix_core::backend::Device as _;
use majestix_core::desc::{Extent, Format, Memory, Region};
use majestix_gl::numerobis::gl::{Api, Capability, GlVersion, Route};
use melon_base::gfx::opengl::context::{self, Context, GlWindow, Options};
use melon_base::gfx::texture_update::PendingInit;
use melon_render::output::{Pacing, PresentMode};
use melon_render::platform::{Limits, Started};
use melon_render::post::shader::{PackShader, PackSource};
use melon_render::{MAX_FRAMES_IN_FLIGHT, MESH_BLOCK_BYTES, Platform};
use miraculix::cast::Cast;

/// OpenGL, for [`melon_render::Renderer`].
pub enum GlPlatform {}

/// GL's way to the window: plain SDR, the frame drawn straight into the
/// default framebuffer; vsync is the swap interval.
pub struct SdrOutput {
    window: GlWindow,
    /// What the swaps do now, for F3.
    mode: Cell<PresentMode>,
}

impl melon_render::output::Output<majestix_gl::OpenGl> for SdrOutput {
    type Shot = std::convert::Infallible;

    /// FIFO waits for vertical blank, immediate doesn't; a mode GL lacks
    /// (mailbox, the FIFO variants) leaves it to vsync, as Vulkan does
    /// with one the surface doesn't offer.
    fn configure(&self, _: &mut majestix_gl::Presenter, pacing: Pacing) {
        let vsync = match pacing.requested {
            Some(PresentMode::Immediate) => false,
            Some(PresentMode::Fifo) => true,
            Some(
                PresentMode::Mailbox | PresentMode::FifoRelaxed | PresentMode::FifoLatestReady,
            )
            | None => pacing.vsync,
        };
        self.window.set_vsync(vsync);
        self.mode.set(if vsync {
            PresentMode::Fifo
        } else {
            PresentMode::Immediate
        });
    }

    fn present_mode(&self, _: &majestix_gl::Presenter) -> Option<PresentMode> {
        Some(self.mode.get())
    }
}

/// What every GL 3.3 core context draws into and samples at least.
const FLOOR: Limits = Limits {
    max_texture_side: 1024,
    max_stage_samplers: 16,
    max_color_attachments: 8,
    independent_blend: false,
};

/// What the rest of the fast path draws with: storage buffers, compute,
/// the culling's GPU draw counts. Multi-draws are taken where offered.
const FAST: [Capability; 5] = [
    Capability::StorageBuffer,
    Capability::StorageInVertex,
    Capability::ComputeShader,
    Capability::ImageLoadStore,
    Capability::IndirectCount,
];

/// The versions and capabilities to ask for: GL 4.6 or 3.3 core with what
/// the context offers but the fast path's; the GL floor switch: 3.3 core
/// with what GL 3.3 has alone (no extension), whatever the driver has more.
fn wanted() -> (&'static [GlVersion], Vec<Capability>) {
    const BEST: [GlVersion; 2] = [GlVersion::gl(4, 6), GlVersion::gl(3, 3)];
    const FLOOR_ONLY: [GlVersion; 1] = [GlVersion::gl(3, 3)];
    if melon_base::gfx::switches::get().gl_floor {
        melon_base::info!("opengl: GL 3.3 alone (the floor switch)");
        let floor = GlVersion::gl(3, 3);
        let core = |c: &Capability| {
            c.routes()
                .iter()
                .any(|r| matches!(r, Route::Core(v) if v.api == Api::Gl && floor.at_least(*v)))
        };
        (
            &FLOOR_ONLY,
            Capability::ALL.iter().copied().filter(core).collect(),
        )
    } else {
        let only = Capability::ALL
            .iter()
            .copied()
            .filter(|c| !FAST.contains(c));
        (&BEST, only.collect())
    }
}

impl Platform for GlPlatform {
    type B = majestix_gl::OpenGl;
    type Output = SdrOutput;
    type Timer = timer::GlTimer;
    /// The context's window surface, dropped after the device.
    type Kept = GlWindow;

    /// The context is current on the calling thread from now on, and the
    /// renderer stays on it.
    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<Started<Self>> {
        let (versions, only) = wanted();
        let options = Options {
            debug: validation,
            frames_in_flight: MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>(),
            versions,
            only: &only,
        };
        let made = context::create_with(window, options)?;
        melon_base::info!(
            "opengl: {} on {}{} ({}, driver {})",
            made.version,
            made.info.name,
            made.info.type_suffix,
            made.info.vendor,
            made.info.driver
        );
        let Context {
            device,
            frames,
            presenter,
            info,
            window,
            ..
        } = made;
        let gl_limits = device.limits();
        // The terrain reads a mesh block as `R32Uint` texels.
        let texels = MESH_BLOCK_BYTES / 4;
        anyhow::ensure!(
            u64::from(gl_limits.texture_buffer_texels) >= texels,
            "buffer textures hold {} texels, the terrain's blocks {texels}",
            gl_limits.texture_buffer_texels
        );
        let limits = Limits {
            max_texture_side: gl_limits.texture_size.max(FLOOR.max_texture_side),
            ..FLOOR
        };
        let timer = timer::GlTimer::new(&device, MAX_FRAMES_IN_FLIGHT);
        Ok(Started {
            // Float depth (core since GL 3.0), for the reversed depth's
            // precision as on Vulkan.
            depth_format: Format::D32Sfloat,
            surface_format: Format::Rgba8Unorm,
            limits,
            info,
            device,
            frames,
            presenter,
            mesh_memory: Memory::Device,
            timer,
            kept: window,
        })
    }

    /// No HDR on GL: the scene stays SDR.
    fn output(
        started: &mut Started<Self>,
        _: &winit::window::Window,
        _: bool,
    ) -> anyhow::Result<SdrOutput> {
        Ok(SdrOutput {
            window: started.kept.clone(),
            mode: Cell::new(PresentMode::Fifo),
        })
    }

    /// The floor's GLSL, its depth as the device clips it.
    fn shader(device: &majestix_gl::Device, shader: melon_render::shaders::Shader) -> &'static str {
        glsl::code(shader, device.depth_zero_to_one())
    }

    /// Shader packs on GL are GL's own GLSL, compiled as such (step 9).
    fn pack_shader(_: &[u32]) -> anyhow::Result<Box<str>> {
        anyhow::bail!("shader packs don't draw on OpenGL yet")
    }

    /// Packs' shaders on GL are vanilla's GLSL, compiled as such (step 9).
    fn pack_source(_: &PackSource<'_>) -> anyhow::Result<PackShader<majestix_gl::OpenGl>> {
        anyhow::bail!("resource pack shaders don't draw on OpenGL yet")
    }

    fn resized(kept: &GlWindow, width: u32, height: u32) {
        kept.resize(width, height);
    }

    /// GL takes the pixels as they are given.
    fn upload_now(
        _: &GlWindow,
        device: &majestix_gl::Device,
        inits: &[PendingInit<majestix_gl::OpenGl>],
    ) -> anyhow::Result<()> {
        for init in inits.iter().filter(|i| device.is_live_texture(i.texture)) {
            for (layer, level, image) in &init.parts {
                let region = Region {
                    mip: *level,
                    layer: *layer,
                    x: 0,
                    y: 0,
                    z: 0,
                    extent: Extent::new(image.width(), image.height()),
                };
                device.write_texture(init.texture, region, image.as_raw());
            }
        }
        Ok(())
    }
}
