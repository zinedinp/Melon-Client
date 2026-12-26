//! Direct3D 12: the device through majestix-dx12, a window's swap chain and
//! the UI shaders as DXIL (SPIRV-Cross and DXC).

use majestix_dx12::numerobis::present::{Encoding, Output};
use majestix_dx12::{
    Device, Direct3D12, Dxil, Factory, Frames, Images, Options, Presenter, WANTED, Window,
};

use super::{DirectX2d, adapter};
use crate::gfx::renderer2d::FRAMES_IN_FLIGHT;
use crate::gfx::ui::{UiShader, UiShaders};
use crate::gfx::{DeviceInfo, switches};

/// The DXIL of the shader `$name` a build script put into `OUT_DIR`:
/// `<name>.dxil` for shader model 6.0, `<name>.6_8.dxil` for 6.8 (empty
/// where nothing differs).
#[macro_export]
macro_rules! built_dxil {
    ($name:literal) => {
        $crate::gfx::directx::dx12::dxil(
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".dxil")),
            include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".6_8.dxil")),
        )
    };
}

/// The two builds of [`built_dxil`](crate::built_dxil) as one shader.
#[must_use]
pub const fn dxil(floor: &'static [u8], draw_parameters: &'static [u8]) -> Dxil {
    let draw_parameters = if draw_parameters.is_empty() {
        None
    } else {
        Some(draw_parameters)
    };
    Dxil::new(floor, draw_parameters)
}

/// Direct3D 12 on an adapter.
pub struct Context {
    pub device: Device,
    pub factory: Factory,
    pub info: DeviceInfo,
}

/// The best adapter's device, the next one where none can be made. `debug`:
/// with the debug layer, where Windows has it installed.
///
/// # Errors
///
/// When no adapter has Direct3D 12 with feature level `11_0`.
pub fn create(debug: bool) -> anyhow::Result<Context> {
    const API: &str = "Direct3D 12";
    let factory = Factory::new(debug)?;
    let options = Options {
        wanted: if switches::get().dx_floor {
            &[]
        } else {
            WANTED
        },
        debug,
        gpu_validation: false,
    };
    let (device, adapter) = adapter::first(API, &factory, |adapter| {
        Device::new(&factory, adapter, &options).map_err(|e| e.to_string())
    })?;
    let info = adapter::describe(API, &adapter, device.plan(), device.runtime());
    Ok(Context {
        device,
        factory,
        info,
    })
}

/// `frames` frames in flight and the presenter to `window` in the first of
/// `outputs` its display takes, vsynced.
///
/// # Errors
///
/// When the window isn't a Win32 one, or out of memory.
///
/// # Safety
///
/// `window` outlives the presenter, and nothing else presents to it.
pub unsafe fn present_to(
    context: &Context,
    window: &winit::window::Window,
    frames: u32,
    outputs: &[Output],
) -> anyhow::Result<(Frames, Presenter)> {
    let to = Window {
        hwnd: adapter::hwnd(window)?,
        outputs,
        pacing: majestix_core::backend::Pacing::Vsync,
        frames,
        images: Images::Auto,
    };
    let ring = Frames::new(&context.device, frames)?;
    // SAFETY: a live window of this process; the rest is the caller's.
    let presenter = unsafe { Presenter::new(&context.device, &context.factory, &to) }?;
    Ok((ring, presenter))
}

/// Logs what the debug layer said since the last call.
pub fn log_messages(device: &Device) {
    for m in device.messages() {
        adapter::log_message(m.error, m.id, &m.text);
    }
}

static VERT: Dxil = crate::built_dxil!("ui.vert");
static FRAG: Dxil = crate::built_dxil!("ui.frag");
static GLINT_FRAG: Dxil = crate::built_dxil!("ui_glint.frag");

impl UiShaders for Direct3D12 {
    fn ui_shader(_: &Device, shader: UiShader) -> &'static Dxil {
        match shader {
            UiShader::Vertex => &VERT,
            UiShader::Fragment => &FRAG,
            UiShader::GlintFragment => &GLINT_FRAG,
        }
    }
}

impl DirectX2d<Direct3D12> {
    /// The 2D renderer for `window`, with the debug layer if asked for.
    ///
    /// # Errors
    ///
    /// When no adapter has Direct3D 12, or the window isn't a Win32 one.
    pub(crate) fn new(window: &winit::window::Window, debug: bool) -> anyhow::Result<Self> {
        let made = create(debug)?;
        // UNORM, as the client's: the colours are coded already.
        let outputs = [Output::Sdr(Encoding::Unorm)];
        // SAFETY: the window outlives the renderer, whose presenter is the
        // only one on it.
        let (frames, presenter) = unsafe { present_to(&made, window, FRAMES_IN_FLIGHT, &outputs) }?;
        let format = presenter.format();
        let level = made.device.plan().level;
        Self::of(
            window,
            (made.device, frames, presenter),
            format,
            made.info,
            level,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prints what the log would say; passes without Direct3D 12 too.
    #[test]
    fn reads_the_driver() {
        let Ok(Context { info, .. }) = create(false) else {
            return;
        };
        println!(
            "{}{} | {} | {} | {} | {}",
            info.name, info.type_suffix, info.vendor, info.backend, info.driver, info.driver_detail
        );
        assert!(info.backend.starts_with("Direct3D 12 ("));
    }
}
