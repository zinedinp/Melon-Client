//! The 2D renderer on Vulkan: the instance, surface and device it draws
//! with, the swapchain, and the UI shaders as SPIR-V.

use ash::vk;
use majestix_core::Spirv;
use majestix_vk::{Frames, PresentConfig, Presenter, Vulkan};
use numerobis::vulkan::swapchain::{Encoding, Output, Pacing};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

use super::{choose_surface_format, device, features, instance};
use crate::gfx::DeviceInfo;
use crate::gfx::renderer2d::{FRAMES_IN_FLIGHT, Ui2d, UiShader, UiShaders};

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

/// The 2D renderer and what it draws with on Vulkan.
pub(crate) struct Vulkan2d {
    /// Before the teardown: the renderer holds the device.
    ui: Ui2d<Vulkan>,
    info: DeviceInfo,
    /// The Vulkan loader's instance version, packed.
    loader_version: u32,
    /// The instance and surface, destroyed after the renderer and with it
    /// every clone of the device: keep it last.
    _teardown: instance::Teardown,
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

/// What [`bring_up`] made: the instance, surface, GPU and device.
struct BringUp {
    entry: ash::Entry,
    instance: ash::Instance,
    debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    surface_loader: ash::khr::surface::Instance,
    surface: vk::SurfaceKHR,
    gpu: device::Gpu,
    layer: majestix_vk::Device,
    queue: majestix_vk::Queue,
}

/// Loads Vulkan and makes the instance, `window`'s surface, the device on
/// the GPU [`device::pick`] chooses, and its queue.
///
/// # Safety
///
/// The handles are made here, so their rules start out true.
unsafe fn bring_up(window: &winit::window::Window, enable_validation: bool) -> anyhow::Result<BringUp> {
    // SAFETY: loading the system's Vulkan loader.
    let entry = unsafe { super::loader::load() }?;
    let display = window.display_handle()?.as_raw();
    let instance::Instance {
        instance,
        debug,
        api,
        extensions,
        ..
    // SAFETY: a fresh instance of this entry.
    } = unsafe { instance::create(&entry, display, enable_validation) }?;
    let (surface_loader, surface) =
        // SAFETY: `instance` is live, and the window outlives the surface.
        unsafe { instance::create_surface(&entry, &instance, display, window.window_handle()?.as_raw()) }?;
    // SAFETY: `instance` and `surface` are live.
    let gpu = unsafe { device::pick(&instance, api, &surface_loader, surface) }?;
    // SAFETY: `gpu.physical` is the instance's.
    let features = unsafe {
        features::probe(
            &instance,
            gpu.physical,
            api,
            &extensions,
            &[
                numerobis::vulkan::Capability::RobustBufferAccess,
                numerobis::vulkan::Capability::PageableDeviceLocalMemory,
            ],
        )
    };
    // SAFETY: `gpu.physical` is the instance's, the features its own.
    let (raw_device, _) = unsafe { device::create(&instance, &gpu, &features) }?;
    // SAFETY: made just now from `features.plan` on `gpu.physical`, with one
    // queue of `gpu.queue_family`; the layer is dropped before the instance.
    let layer = unsafe {
        majestix_vk::Device::adopt(
            &instance,
            gpu.physical,
            raw_device,
            features.plan.clone(),
            &[(gpu.queue_family, 1)],
        )
    }?;
    let queue = layer.queue(gpu.queue_family, 0)?;
    Ok(BringUp {
        entry,
        instance,
        debug,
        surface_loader,
        surface,
        gpu,
        layer,
        queue,
    })
}

impl Vulkan2d {
    /// The 2D renderer for `window`, with the validation layer if asked for.
    ///
    /// # Errors
    ///
    /// When Vulkan, a GPU or the swapchain can't be set up.
    pub(crate) fn new(window: &winit::window::Window, enable_validation: bool) -> anyhow::Result<Self> {
        // SAFETY: everything is made here, so the module's rules start out true.
        let BringUp {
            entry,
            instance,
            debug,
            surface_loader,
            surface,
            gpu,
            layer,
            queue,
        } = unsafe { bring_up(window, enable_validation) }?;
        let frames = Frames::new(&layer, &queue, FRAMES_IN_FLIGHT)?;
        // SAFETY: `surface` is the instance's and outlives the presenter
        // (the renderer goes before the teardown), and `device::pick` chose
        // a family that presents to it.
        let presenter = unsafe { Presenter::new(&layer, &entry, surface, &frames, present_config()) }?;
        let surface_format = choose_surface_format(&presenter)?.format;
        let format = majestix_vk::format::to_desc(surface_format)
            .ok_or_else(|| anyhow::anyhow!("surface format {surface_format:?} has no neutral name"))?;
        // SAFETY: `entry` holds the loaded Vulkan loader.
        let loader_version = unsafe { entry.try_enumerate_instance_version() }
            .ok()
            .flatten()
            .unwrap_or(vk::API_VERSION_1_0);
        let size = window.inner_size();
        let ui = Ui2d::new(layer, frames, presenter, format, (size.width, size.height))?;
        // SAFETY: the instance's own surface and messenger; kept last, so it
        // drops after every clone of the device.
        let teardown = unsafe { instance::Teardown::new(entry, instance, debug, (surface_loader, surface)) };
        Ok(Self {
            ui,
            info: gpu.info,
            loader_version,
            _teardown: teardown,
        })
    }

    pub(crate) fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// The Vulkan loader's version, e.g. "1.4.304".
    pub(crate) fn version(&self) -> String {
        let v = self.loader_version;
        format!(
            "{}.{}.{}",
            vk::api_version_major(v),
            vk::api_version_minor(v),
            vk::api_version_patch(v)
        )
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
