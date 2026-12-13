//! GL on a window: the context and surface through glutin, majestix-gl's
//! device in it, its frames and the presenter that swaps the surface.

use std::ffi::CString;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use glutin::config::{Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, GlProfile, NotCurrentGlContext, PossiblyCurrentContext,
    Version,
};
use glutin::display::{Display, DisplayApiPreference, GlDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use majestix_core::desc::Format;
use majestix_gl::numerobis::gl::{Api, Capability, GlVersion, Kind};
use majestix_gl::{Frames, Presenter, Severity};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};

use crate::gfx::DeviceInfo;

/// The driver's debug warnings (high and medium severity) so far.
static DEBUG_WARNINGS: AtomicUsize = AtomicUsize::new(0);

/// How many warnings the driver's debug output gave, in every context with
/// debug on: the GPU tests want none.
#[must_use]
pub fn debug_warnings() -> usize {
    DEBUG_WARNINGS.load(Ordering::Relaxed)
}

/// The window's surface and context, shared with the presenter's swap.
struct Surfaces {
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
}

/// The window's side of the context: resized with the window.
#[derive(Clone)]
pub struct GlWindow(Rc<Surfaces>);

impl GlWindow {
    /// The surface follows the window (EGL needs it; WGL ignores it).
    pub fn resize(&self, width: u32, height: u32) {
        if let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) {
            self.0.surface.resize(&self.0.context, w, h);
        }
    }

    /// Swaps wait for vertical blank, or not; a driver that refuses keeps
    /// its own.
    pub fn set_vsync(&self, vsync: bool) {
        let interval = if vsync {
            SwapInterval::Wait(NonZeroU32::MIN)
        } else {
            SwapInterval::DontWait
        };
        let _ = self.0.surface.set_swap_interval(&self.0.context, interval);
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
    /// The same context's functions, for what majestix-gl doesn't wrap:
    /// timer queries, which leave every binding as it was.
    pub raw: Rc<majestix_gl::glow::Context>,
}

/// The contexts tried, best first: the GL floor is 3.3 core, GLES 3.0.
pub const VERSIONS: [GlVersion; 3] = [
    GlVersion::gl(4, 6),
    GlVersion::gl(3, 3),
    GlVersion::es(3, 0),
];

/// How [`create_with`] makes the context.
#[derive(Debug, Clone, Copy)]
pub struct Options<'a> {
    /// The driver's debug output.
    pub debug: bool,
    pub frames_in_flight: u32,
    /// The versions tried, best first.
    pub versions: &'a [GlVersion],
    /// No capability beyond these, even where the context offers more
    /// (`&[]`: the floor's alone).
    pub only: &'a [Capability],
}

/// glutin's name of `version`.
const fn context_api(version: GlVersion) -> ContextApi {
    let v = Some(Version::new(version.major, version.minor));
    match version.api {
        Api::Gl => ContextApi::OpenGl(v),
        Api::Es => ContextApi::Gles(v),
    }
}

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
        .reduce(|a, b| {
            if b.num_samples() < a.num_samples() {
                b
            } else {
                a
            }
        })
        .ok_or_else(|| anyhow::anyhow!("no GL config fits the window"))
}

/// GL on `window` with `frames_in_flight` frames, vsynced, with the
/// driver's debug output if asked for.
///
/// # Errors
///
/// When no GL 3.3 or GLES 3.0 context comes up on the window.
pub fn create(
    window: &winit::window::Window,
    debug: bool,
    frames_in_flight: u32,
) -> anyhow::Result<Context> {
    create_with(
        window,
        Options {
            debug,
            frames_in_flight,
            versions: &VERSIONS,
            only: Capability::ALL,
        },
    )
}

/// GL on `window` as `options` say, vsynced.
///
/// # Errors
///
/// When none of the versions comes up on the window.
pub fn create_with(
    window: &winit::window::Window,
    options: Options<'_>,
) -> anyhow::Result<Context> {
    let Options {
        debug,
        frames_in_flight,
        versions,
        only,
    } = options;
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
    let context = versions.iter().find_map(|&version| {
        let api = context_api(version);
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
    let mut device = unsafe {
        majestix_gl::Device::with_capabilities(
            |name| {
                let name = CString::from(name);
                display.get_proc_address(&name)
            },
            only,
        )
    }?;
    if debug {
        device.set_debug_callback(|severity, text| match severity {
            Severity::High | Severity::Medium => {
                DEBUG_WARNINGS.fetch_add(1, Ordering::Relaxed);
                crate::warn!("opengl: {text}");
            }
            Severity::Low => crate::info!("opengl: {text}"),
            Severity::Notification => crate::info!("opengl-note: {text}"),
        });
    }
    // SAFETY: as for the device: the context is current on this thread.
    let raw = Rc::new(unsafe {
        majestix_gl::glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
    });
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
        raw,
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
