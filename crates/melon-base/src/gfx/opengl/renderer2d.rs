//! The 2D renderer on OpenGL: the context and surface on the window, the
//! presenter that swaps them, and the UI shaders as GLSL.

use std::ffi::CString;
use std::num::NonZeroU32;
use std::rc::Rc;

use glutin::config::{Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    Version,
};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use majestix_core::desc::Format;
use majestix_gl::numerobis::gl::{Api, Kind};
use majestix_gl::{Frames, OpenGl, Presenter};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};

use crate::gfx::DeviceInfo;
use crate::gfx::renderer2d::{FRAMES_IN_FLIGHT, Ui2d, UiShader, UiShaders};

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

/// The window's context and surface: swapped by the presenter, resized
/// with the window.
struct Window {
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

/// The 2D renderer and what it draws with on GL.
pub(crate) struct OpenGl2d {
    /// Before the window: the renderer's objects go while it is current.
    ui: Ui2d<OpenGl>,
    info: DeviceInfo,
    version: String,
    window: Rc<Window>,
}

/// The contexts tried, best first: the GL floor is 3.3 core, GLES 3.0.
const CONTEXTS: [ContextApi; 3] = [
    ContextApi::OpenGl(Some(Version::new(4, 6))),
    ContextApi::OpenGl(Some(Version::new(3, 3))),
    ContextApi::Gles(Some(Version::new(3, 0))),
];

/// Where GL comes from on this platform.
fn preference(window: RawWindowHandle) -> DisplayApiPreference {
    #[cfg(windows)]
    {
        DisplayApiPreference::WglThenEgl(Some(window))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = window;
        DisplayApiPreference::Cgl
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = window;
        DisplayApiPreference::Egl
    }
}

/// The config with the fewest samples: the UI wants no multisampling.
fn pick_config(display: &Display, window: RawWindowHandle) -> anyhow::Result<Config> {
    let template = ConfigTemplateBuilder::new()
        .compatible_with_native_window(window)
        .build();
    // SAFETY: the template names the live window.
    let configs = unsafe { display.find_configs(template) }?;
    configs
        .reduce(|a, b| if b.num_samples() < a.num_samples() { b } else { a })
        .ok_or_else(|| anyhow::anyhow!("no GL config fits the window"))
}

impl OpenGl2d {
    /// The 2D renderer for `window`, with the driver's debug output if
    /// asked for.
    ///
    /// # Errors
    ///
    /// When no GL 3.3 or GLES 3.0 context comes up on the window.
    pub(crate) fn new(window: &winit::window::Window, debug: bool) -> anyhow::Result<Self> {
        let raw_display = window.display_handle()?.as_raw();
        let raw_window = window.window_handle()?.as_raw();
        // SAFETY: the window's own display, which outlives the context.
        let display = unsafe { Display::new(raw_display, preference(raw_window)) }?;
        let config = pick_config(&display, raw_window)?;
        let size = window.inner_size();
        let surface_attrs = SurfaceAttributesBuilder::<WindowSurface>::new().build(
            raw_window,
            NonZeroU32::new(size.width.max(1)).unwrap_or(NonZeroU32::MIN),
            NonZeroU32::new(size.height.max(1)).unwrap_or(NonZeroU32::MIN),
        );
        // SAFETY: the window outlives the surface (the renderer goes first).
        let surface = unsafe { display.create_window_surface(&config, &surface_attrs) }?;
        let mut errors = Vec::new();
        let context = CONTEXTS.iter().find_map(|&api| {
            let attrs = ContextAttributesBuilder::new()
                .with_profile(GlProfile::Core)
                .with_debug(debug)
                .with_context_api(api)
                .build(Some(raw_window));
            // SAFETY: a context for this display's config and window.
            match unsafe { display.create_context(&config, &attrs) } {
                Ok(context) => Some(context),
                Err(e) => {
                    errors.push(format!("{api:?}: {e}"));
                    None
                }
            }
        });
        let context = context
            .ok_or_else(|| anyhow::anyhow!("no GL context ({})", errors.join("; ")))?
            .make_current(&surface)?;
        // Vsync, as the Vulkan path's FIFO; a driver that refuses keeps its own.
        let _ = surface.set_swap_interval(&context, SwapInterval::Wait(NonZeroU32::MIN));
        // SAFETY: the context was just made current on this thread and stays
        // so while the renderer (and with it every clone of the device) lives.
        let device = unsafe {
            majestix_gl::Device::new(|name| {
                let name = CString::from(name);
                display.get_proc_address(&name)
            })
        }?;
        let info = device_info(&device);
        let version = device.plan().offer.info.version.to_string();
        let gl_window = Rc::new(Window { surface, context });
        let swap = Rc::clone(&gl_window);
        let presenter = Presenter::new(&device, Format::Rgba8Unorm, move || {
            swap.surface
                .swap_buffers(&swap.context)
                .map_err(|e| majestix_gl::Error::Present(e.to_string()))
        });
        let frames = Frames::new(&device, FRAMES_IN_FLIGHT);
        let ui = Ui2d::new(device, frames, presenter, Format::Rgba8Unorm, (size.width, size.height))?;
        Ok(Self {
            ui,
            info,
            version,
            window: gl_window,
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

    /// The surface follows the window (EGL needs it; WGL ignores it).
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        if let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) {
            self.window.surface.resize(&self.window.context, w, h);
        }
        self.ui.resize(width, height);
    }
}

/// What the F3 overlay shows of a GL context.
fn device_info(device: &majestix_gl::Device) -> DeviceInfo {
    let strings = device.strings();
    let offer = &device.plan().offer;
    let identity = offer.identity;
    let type_suffix = match identity.kind {
        Kind::Software(_) => " (software)",
        Kind::Layered(_) | Kind::Hardware => "",
    };
    DeviceInfo {
        name: strings.renderer.clone(),
        type_suffix,
        vendor: identity
            .vendor
            .name()
            .map_or_else(|| strings.vendor.clone(), str::to_owned),
        backend: offer.info.version.to_string(),
        driver: offer
            .info
            .driver
            .or(offer.info.mesa)
            .map_or_else(|| strings.version.clone(), |v| v.to_string()),
        driver_detail: strings.version.clone(),
        gpu: numerobis::pci::Gpu {
            vendor: identity.vendor,
            device: 0,
            architecture: identity.architecture,
        },
    }
}
