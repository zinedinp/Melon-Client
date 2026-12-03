//! The 2D renderer on OpenGL: the [`context`](super::context) on the
//! window and the UI shaders as GLSL.

use majestix_core::desc::Format;
use majestix_gl::OpenGl;
use majestix_gl::numerobis::gl::Api;

use super::context::{self, GlWindow};
use crate::gfx::DeviceInfo;
use crate::gfx::renderer2d::{FRAMES_IN_FLIGHT, Ui2d};
use crate::gfx::ui::{UiShader, UiShaders};

/// `<name>`'s GLSL from `build.rs`: desktop GL 3.3, then GLES 3.0.
macro_rules! glsl {
    ($name:literal) => {
        (
            include_str!(concat!(env!("OUT_DIR"), "/", $name, ".glsl")),
            include_str!(concat!(env!("OUT_DIR"), "/", $name, ".es.glsl")),
        )
    };
}

const VERT: (&str, &str) = glsl!("ui.vert");
const FRAG: (&str, &str) = glsl!("ui.frag");
const GLINT_FRAG: (&str, &str) = glsl!("ui_glint.frag");

impl UiShaders for OpenGl {
    fn ui_shader(device: &majestix_gl::Device, shader: UiShader) -> &'static str {
        let (gl, es) = match shader {
            UiShader::Vertex => VERT,
            UiShader::Fragment => FRAG,
            UiShader::GlintFragment => GLINT_FRAG,
        };
        if device.plan().offer.info.version.api == Api::Es {
            es
        } else {
            gl
        }
    }
}

/// The 2D renderer and what it draws with on GL.
pub(crate) struct OpenGl2d {
    /// Before the window: the renderer's objects go while it is current.
    ui: Ui2d<OpenGl>,
    info: DeviceInfo,
    version: String,
    window: GlWindow,
}

impl OpenGl2d {
    /// The 2D renderer for `window`, with the driver's debug output if
    /// asked for.
    ///
    /// # Errors
    ///
    /// When no GL 3.3 or GLES 3.0 context comes up on the window.
    pub(crate) fn new(window: &winit::window::Window, debug: bool) -> anyhow::Result<Self> {
        let made = context::create(window, debug, FRAMES_IN_FLIGHT)?;
        let size = window.inner_size();
        let ui = Ui2d::new(
            made.device,
            made.frames,
            made.presenter,
            Format::Rgba8Unorm,
            (size.width, size.height),
        )?;
        Ok(Self {
            ui,
            info: made.info,
            version: made.version,
            window: made.window,
        })
    }

    pub(crate) fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// The context's version, e.g. "OpenGL 4.6" or "OpenGL ES 3.2".
    pub(crate) fn version(&self) -> String {
        self.version.clone()
    }

    pub(crate) fn ui(&self) -> &Ui2d<OpenGl> {
        &self.ui
    }

    pub(crate) fn ui_mut(&mut self) -> &mut Ui2d<OpenGl> {
        &mut self.ui
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.window.resize(width, height);
        self.ui.resize(width, height);
    }
}
