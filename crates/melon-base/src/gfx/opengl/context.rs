//! GL on a window: the context and surface through glutin, majestix-gl's
//! device in it, its frames and the presenter that swaps the surface.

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
use majestix_gl::numerobis::gl::Kind;
use majestix_gl::{Frames, Presenter};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};

use crate::gfx::DeviceInfo;

/// The window's surface and context, shared with the presenter's swap.
struct Surfaces {
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

/// The window's side of the context: resized with the window.
pub struct GlWindow(Rc<Surfaces>);

impl GlWindow {
    /// The surface follows the window (EGL needs it; WGL ignores it).
    pub fn resize(&self, width: u32, height: u32) {
        if let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) {
            self.0.surface.resize(&self.0.context, w, h);
        }
    }
}

/// What [`create`] makes. The context is current on the thread that made
/// it and stays so while the device lives: GL is reached from it only.
pub struct Context {
    pub device: majestix_gl::Device,
    pub frames: Frames,
    /// Swaps in [`Format::Rgba8Unorm`].
    pub presenter: Presenter,
    pub info: DeviceInfo,
    /// The context's version, e.g. "OpenGL 4.6" or "OpenGL ES 3.2".
    pub version: String,
    /// Dropped after the device and the presenter.
    pub window: GlWindow,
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

/// The config with the fewest samples: nothing draws multisampled into
/// the window.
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

/// GL on `window` with `frames_in_flight` frames, vsynced, with the
/// driver's debug output if asked for.
///
/// # Errors
///
/// When no GL 3.3 or GLES 3.0 context comes up on the window.
pub fn create(window: &winit::window::Window, debug: bool, frames_in_flight: u32) -> anyhow::Result<Context> {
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
    // SAFETY: the window outlives the surface (the context goes first).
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
    // so while the device (and every clone of it) lives.
    let device = unsafe {
        majestix_gl::Device::new(|name| {
            let name = CString::from(name);
            display.get_proc_address(&name)
        })
    }?;
    let info = device_info(&device);
    let version = device.plan().offer.info.version.to_string();
    let surfaces = Rc::new(Surfaces { surface, context });
    let swap = Rc::clone(&surfaces);
    let presenter = Presenter::new(&device, Format::Rgba8Unorm, move || {
        swap.surface
            .swap_buffers(&swap.context)
            .map_err(|e| majestix_gl::Error::Present(e.to_string()))
    });
    let frames = Frames::new(&device, frames_in_flight);
    Ok(Context {
        device,
        frames,
        presenter,
        info,
        version,
        window: GlWindow(surfaces),
    })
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
