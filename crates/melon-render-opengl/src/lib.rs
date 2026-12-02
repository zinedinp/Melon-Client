//! The Melon renderer on OpenGL: [`GlPlatform`] makes the context on the
//! window (WGL then EGL on Windows, EGL elsewhere, CGL on macOS; GL 4.6,
//! 3.3 core, then GLES 3.0) and majestix-gl's device in it.
//!
//! The renderer draws on GL once its parts are universal; until then
//! `melon_render::Renderer` takes Vulkan only. What only GL needs lands
//! here: the GLSL build of Melon's shaders, the floor's variants, the
//! depth fixup, pack shaders compiled as GL's own GLSL.

use melon_base::gfx::opengl::context::{self, Context};
use melon_render::{MAX_FRAMES_IN_FLIGHT, Platform};
use miraculix::cast::Cast;

/// OpenGL, for [`melon_render::Renderer`].
pub enum GlPlatform {}

impl Platform for GlPlatform {
    type B = majestix_gl::OpenGl;
    type Started = Context;

    /// The context is current on the calling thread from now on, and the
    /// renderer stays on it.
    unsafe fn bring_up(window: &winit::window::Window, validation: bool) -> anyhow::Result<Context> {
        let made = context::create(window, validation, MAX_FRAMES_IN_FLIGHT.wrapping_as::<u32>())?;
        melon_base::info!(
            "opengl: {} on {}{} ({}, driver {})",
            made.version,
            made.info.name,
            made.info.type_suffix,
            made.info.vendor,
            made.info.driver
        );
        Ok(made)
    }
}
