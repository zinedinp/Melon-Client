//! What one graphics API brings to the renderer: its majestix backend and
//! how it starts on a window. `melon-render-vulkan` and
//! `melon-render-opengl` implement it; the renderer is generic over it.
//!
//! The renderer's parts that still call majestix-vk are bounded by
//! [`OnVulkan`]; each turns to [`Platform`] once it records through
//! majestix-core's traits.

use majestix_core::backend::Backend;
use melon_base::gfx::vulkan::device;

/// One graphics API.
pub trait Platform: Sized + 'static {
    type B: Backend;
    /// What [`bring_up`](Self::bring_up) hands the renderer.
    type Started;
    /// The way from the frame to the window: Vulkan's HDR output.
    type Output: crate::output::Output<Self::B>;

    /// The device and presenter for `window`, with the API's validation
    /// or debug output if asked for.
    ///
    /// # Errors
    ///
    /// When the API can't be loaded or no device draws to the window.
    ///
    /// # Safety
    ///
    /// `window` outlives what is made for it.
    unsafe fn bring_up(
        window: &winit::window::Window,
        validation: bool,
    ) -> anyhow::Result<Self::Started>;

    /// The output for what `started` brought up on `window`; `hdr_scene`:
    /// the scene is drawn in 16-bit float (full HDR).
    ///
    /// # Errors
    ///
    /// When the output's pass can't be made.
    fn output(
        started: &mut Self::Started,
        window: &winit::window::Window,
        hdr_scene: bool,
    ) -> anyhow::Result<Self::Output>;
}

/// A platform on Vulkan: the bound of the renderer's parts that aren't
/// universal yet.
pub trait OnVulkan: Platform<B = majestix_vk::Vulkan, Started = VulkanStarted> {}

impl<P: Platform<B = majestix_vk::Vulkan, Started = VulkanStarted>> OnVulkan for P {}

/// What a Vulkan bring-up hands over. The device keeps the instance and
/// the surface alive until it goes.
pub struct VulkanStarted {
    /// The instance lists HDR colour spaces.
    pub color_spaces: bool,
    pub gpu: device::Gpu,
    pub device: majestix_vk::Device,
    pub queue: majestix_vk::Queue,
    /// [`MAX_FRAMES_IN_FLIGHT`](crate::MAX_FRAMES_IN_FLIGHT) of them.
    pub frames: majestix_vk::Frames,
    /// With no swapchain before the first acquire.
    pub presenter: majestix_vk::Presenter,
    /// Where meshes go: VRAM the CPU maps, or VRAM through staging.
    pub mesh_memory: majestix_core::desc::Memory,
}
