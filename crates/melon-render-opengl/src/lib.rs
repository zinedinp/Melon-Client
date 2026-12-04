//! The Melon renderer on OpenGL: [`GlPlatform`] makes the context on the
//! window (WGL then EGL on Windows, EGL elsewhere, CGL on macOS; GL 4.6,
//! 3.3 core, then GLES 3.0) and majestix-gl's device in it.
//!
//! The renderer draws on GL once its parts are universal; until then
//! `melon_render::Renderer` takes Vulkan only. What only GL needs lands
//! here: the GLSL build of Melon's shaders, the floor's variants, the
//! depth fixup, pack shaders compiled as GL's own GLSL.

use majestix_core::backend::Device as _;
use majestix_core::desc::{Extent, Format, Memory, Region};
use melon_base::gfx::opengl::context::{self, Context, GlWindow};
use melon_base::gfx::texture_update::PendingInit;
use melon_render::platform::{Limits, Started};
use melon_render::post::shader::{PackShader, PackSource};
use melon_render::query::Untimed;
use melon_render::{MAX_FRAMES_IN_FLIGHT, Platform};
use miraculix::cast::Cast;

/// OpenGL, for [`melon_render::Renderer`].
pub enum GlPlatform {}

/// GL's way to the window: plain SDR, the frame drawn straight into the
/// default framebuffer.
pub struct SdrOutput;

impl melon_render::output::Output<majestix_gl::OpenGl> for SdrOutput {
    type Shot = std::convert::Infallible;

    /// Nothing yet: the context swaps vsynced (the interval follows with the
    /// client on GL).
    fn configure(&self, _: &mut majestix_gl::Presenter, _: melon_render::output::Pacing) {}
}

/// What every GL 3.3 core context draws into and samples at least.
const FLOOR: Limits = Limits {
    max_texture_side: 1024,
    max_stage_samplers: 16,
    max_color_attachments: 8,
    independent_blend: false,
};

impl Platform for GlPlatform {
    type B = majestix_gl::OpenGl;
    type Output = SdrOutput;
    type Timer = Untimed;
    /// The context's window surface, dropped after the device.
    type Kept = GlWindow;

    /// The context is current on the calling thread from now on, and the
    /// renderer stays on it.
    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<Started<Self>> {
        let made = context::create(window, validation, MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>())?;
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
        let limits = Limits {
            max_texture_side: device.limits().texture_size.max(FLOOR.max_texture_side),
            ..FLOOR
        };
        Ok(Started {
            depth_format: Format::X8D24Unorm,
            surface_format: Format::Rgba8Unorm,
            limits,
            info,
            device,
            frames,
            presenter,
            mesh_memory: Memory::Device,
            timer: Untimed,
            kept: window,
        })
    }

    /// No HDR on GL: the scene stays SDR.
    fn output(
        _: &mut Started<Self>,
        _: &winit::window::Window,
        _: bool,
    ) -> anyhow::Result<SdrOutput> {
        Ok(SdrOutput)
    }

    /// None yet: Melon's shaders as GLSL come with the client on GL (step 7);
    /// a pipeline of this fails to link.
    fn shader(_: &majestix_gl::Device, _: melon_render::shaders::Shader) -> &'static str {
        ""
    }

    /// Shader packs on GL are GL's own GLSL, compiled as such (step 9).
    fn pack_shader(_: &[u32]) -> anyhow::Result<Box<str>> {
        anyhow::bail!("shader packs don't draw on OpenGL yet")
    }

    /// Packs' shaders on GL are vanilla's GLSL, compiled as such (step 9).
    fn pack_source(_: &PackSource<'_>) -> anyhow::Result<PackShader<majestix_gl::OpenGl>> {
        anyhow::bail!("resource pack shaders don't draw on OpenGL yet")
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
