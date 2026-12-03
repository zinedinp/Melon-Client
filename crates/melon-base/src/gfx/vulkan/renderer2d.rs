//! The 2D renderer on Vulkan: the instance, surface and device it draws
//! with, the swapchain, and the UI shaders as SPIR-V.

use ash::vk;
use majestix_core::Spirv;
use majestix_vk::{Frames, PresentConfig, Presenter, Vulkan};
use numerobis::vulkan::swapchain::{Encoding, Output, Pacing};
use numerobis::vulkan::{ApiVersion, Capability};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use super::{choose_surface_format, device, instance};
use crate::gfx::DeviceInfo;
use crate::gfx::renderer2d::{FRAMES_IN_FLIGHT, Ui2d};
use crate::gfx::ui::{UiShader, UiShaders};

static VERT: Spirv = crate::built_shader!("ui.vert");
static FRAG: Spirv = crate::built_shader!("ui.frag");
static GLINT_FRAG: Spirv = crate::built_shader!("ui_glint.frag");

impl UiShaders for Vulkan {
    fn ui_shader(_: &majestix_vk::Device, shader: UiShader) -> &'static Spirv<'static> {
        match shader {
            UiShader::Vertex => &VERT,
            UiShader::Fragment => &FRAG,
            UiShader::GlintFragment => &GLINT_FRAG,
        }
    }
}

/// The 2D renderer and what it draws with on Vulkan. The device keeps
/// the instance and the surface alive until it goes.
pub(crate) struct Vulkan2d {
    ui: Ui2d<Vulkan>,
    info: DeviceInfo,
    /// The Vulkan loader's version.
    loader_version: ApiVersion,
}

/// FIFO, in UNORM as the client's (an `_SRGB` format would encode the
/// colour a second time).
fn present_config() -> PresentConfig {
    PresentConfig {
        pacing: Pacing::Vsync,
        requested: None,
        outputs: vec![Output::Sdr(Encoding::Unorm)],
        usage: vk::ImageUsageFlags::empty(),
        ..PresentConfig::default()
    }
}

/// What the 2D renderer asks of a device: what the swapchain and memory
/// heuristics use.
const WANTED: &[Capability] = &[
    Capability::RobustBufferAccess,
    Capability::PageableDeviceLocalMemory,
];

impl Vulkan2d {
    /// The 2D renderer for `window`, with the validation layer if asked for.
    ///
    /// # Errors
    ///
    /// When Vulkan, a GPU or the swapchain can't be set up.
    pub(crate) fn new(window: &winit::window::Window, enable_validation: bool) -> anyhow::Result<Self> {
        let display = window.display_handle()?.as_raw();
        let instance = instance::create(Some(display), enable_validation)?;
        // SAFETY: the window outlives the renderer, which holds the only
        // device the surface is kept alive by.
        let surface = unsafe { instance.surface(display, window.window_handle()?.as_raw()) }?;
        let gpu = device::pick(&instance, Some(&surface), WANTED)?;
        let (layer, queue) = device::create(&instance, &gpu)?;
        let frames = Frames::new(&layer, &queue, FRAMES_IN_FLIGHT)?;
        let presenter = Presenter::on_surface(&layer, &instance, &surface, &frames, present_config())?;
        let surface_format = choose_surface_format(&presenter)?.format;
        let format = majestix_vk::format::to_desc(surface_format)
            .ok_or_else(|| anyhow::anyhow!("surface format {surface_format:?} has no neutral name"))?;
        let size = window.inner_size();
        let ui = Ui2d::new(layer, frames, presenter, format, (size.width, size.height))?;
        Ok(Self {
            ui,
            info: gpu.info,
            loader_version: instance.loader_version(),
        })
    }

    pub(crate) fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// The Vulkan loader's version, e.g. "1.4".
    pub(crate) fn version(&self) -> String {
        self.loader_version.to_string()
    }

    pub(crate) fn ui(&self) -> &Ui2d<Vulkan> {
        &self.ui
    }

    pub(crate) fn ui_mut(&mut self) -> &mut Ui2d<Vulkan> {
        &mut self.ui
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.ui.resize(width, height);
    }
}
