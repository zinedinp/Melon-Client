//! The 2D renderer on Direct3D 12: the [`device`](super::device) with a
//! swap chain on the window and the UI shaders as DXIL.

use majestix_dx12::numerobis::present::{Encoding, Output};
use majestix_dx12::{Direct3D12, Dxil};

use super::device;
use crate::gfx::DeviceInfo;
use crate::gfx::renderer2d::{FRAMES_IN_FLIGHT, Ui2d};
use crate::gfx::ui::{UiShader, UiShaders};

static VERT: Dxil = crate::built_dxil!("ui.vert");
static FRAG: Dxil = crate::built_dxil!("ui.frag");
static GLINT_FRAG: Dxil = crate::built_dxil!("ui_glint.frag");

impl UiShaders for Direct3D12 {
    fn ui_shader(_: &majestix_dx12::Device, shader: UiShader) -> &'static Dxil {
        match shader {
            UiShader::Vertex => &VERT,
            UiShader::Fragment => &FRAG,
            UiShader::GlintFragment => &GLINT_FRAG,
        }
    }
}

/// The 2D renderer and what it draws with on Direct3D 12.
pub(crate) struct DirectX2d {
    ui: Ui2d<Direct3D12>,
    info: DeviceInfo,
    version: String,
}

impl DirectX2d {
    /// The 2D renderer for `window`, with the debug layer if asked for.
    ///
    /// # Errors
    ///
    /// When no adapter has Direct3D 12, or the window isn't a Win32 one.
    pub(crate) fn new(window: &winit::window::Window, debug: bool) -> anyhow::Result<Self> {
        let made = device::create(debug)?;
        // UNORM, as the client's: the colours are coded already.
        let outputs = [Output::Sdr(Encoding::Unorm)];
        // SAFETY: the window outlives the renderer, whose presenter is the
        // only one on it.
        let (frames, presenter) =
            unsafe { device::present_to(&made, window, FRAMES_IN_FLIGHT, &outputs) }?;
        let format = presenter
            .format()
            .ok_or_else(|| anyhow::anyhow!("a swap chain format majestix-core doesn't name"))?;
        let version = made.version();
        let size = window.inner_size();
        let ui = Ui2d::new(
            made.device,
            frames,
            presenter,
            format,
            (size.width, size.height),
        )?;
        Ok(Self {
            ui,
            info: made.info,
            version,
        })
    }

    pub(crate) fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// The feature level, e.g. `12_2`.
    pub(crate) fn version(&self) -> String {
        self.version.clone()
    }

    pub(crate) fn ui(&self) -> &Ui2d<Direct3D12> {
        &self.ui
    }

    pub(crate) fn ui_mut(&mut self) -> &mut Ui2d<Direct3D12> {
        &mut self.ui
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.ui.resize(width, height);
    }
}
