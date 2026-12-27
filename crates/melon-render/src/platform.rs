//! What one graphics API brings to the renderer: its majestix backend, how
//! it starts on a window, and the hooks only it fills (the way to the
//! window, the timer, uploads at once). `melon-render-vulkan`,
//! `melon-render-dx12`, `melon-render-dx11` and `melon-render-opengl`
//! implement it; the renderer is generic over it.

use majestix_core::backend::Backend;
use majestix_core::desc::{Constant, Format, Memory};
use melon_base::gfx::DeviceInfo;
use melon_base::gfx::texture_update::PendingInit;

/// One stage of a shader pack's pipelines, for
/// [`Platform::translate_ahead`].
#[derive(Debug, Clone, PartialEq)]
pub struct PackStage {
    /// Its SPIR-V.
    pub words: Vec<u32>,
    /// `(constant_id, value)`.
    pub constants: Vec<(u32, Constant)>,
}

/// One graphics API.
pub trait Platform: Sized + 'static {
    type B: Backend + melon_base::gfx::ui::UiShaders + majestix_aa::AaShaders;
    /// The way from the frame to the window: Vulkan's HDR output.
    type Output: crate::output::Output<Self::B>;
    /// GPU time and shading per pass: Vulkan's queries.
    type Timer: crate::query::Timer<Self::B>;
    /// What the platform keeps until the renderer goes, dropped after the
    /// device: Vulkan's queue and pipeline cache, GL's window surface.
    type Kept;

    /// The output takes a 16-bit float scene (full HDR): Vulkan's output
    /// pass; without one the scene is drawn in the window's format.
    const HDR_SCENE: bool = false;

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
    ) -> anyhow::Result<Started<Self>>;

    /// The output for what `started` brought up on `window`; `hdr_scene`:
    /// the scene is drawn in 16-bit float (full HDR).
    ///
    /// # Errors
    ///
    /// When the output's pass can't be made.
    fn output(
        started: &mut Started<Self>,
        window: &winit::window::Window,
        hdr_scene: bool,
    ) -> anyhow::Result<Self::Output>;

    /// Uploads `inits` at once, waiting for just that: a burst too big for
    /// the frame's staging buffer (the block atlas while loading).
    ///
    /// # Errors
    ///
    /// Out of memory, or the device is lost.
    fn upload_now(
        kept: &Self::Kept,
        device: &<Self::B as Backend>::Device,
        inits: &[PendingInit<Self::B>],
    ) -> anyhow::Result<()>;

    /// Melon's `shader` for `device`.
    fn shader(
        device: &<Self::B as Backend>::Device,
        shader: crate::shaders::Shader,
    ) -> &'static <Self::B as Backend>::ShaderCode;

    /// A shader pack program's stage from the SPIR-V the pack compiled to.
    ///
    /// # Errors
    ///
    /// When the API takes no SPIR-V or the words aren't any.
    fn pack_shader(words: &[u32]) -> anyhow::Result<Box<<Self::B as Backend>::ShaderCode>>;

    /// Whether [`pack_shader`](Self::pack_shader)'s stages are translated
    /// with their constants, slowly enough for
    /// [`translate_ahead`](Self::translate_ahead).
    const TRANSLATES_PACKS: bool = false;

    /// The stages a shader pack's pipelines are about to be made of, in
    /// that order, to be translated on other threads.
    fn translate_ahead(_device: &<Self::B as Backend>::Device, _stages: Vec<PackStage>) {}

    /// A resource pack's shader (vanilla's GLSL: post chains, GUI and core
    /// shaders) built for this API.
    ///
    /// # Errors
    ///
    /// When it doesn't compile or doesn't fit its pipeline.
    fn pack_source(
        src: &crate::post::shader::PackSource<'_>,
    ) -> anyhow::Result<crate::post::shader::PackShader<Self::B>>;

    /// The largest device-local heap's use and budget, as of the last read;
    /// `None` where the driver doesn't tell.
    fn vram(_device: &<Self::B as Backend>::Device) -> Option<(u64, u64)> {
        None
    }

    /// The window is `width` by `height` now: GL's surface follows it.
    fn resized(_kept: &Self::Kept, _width: u32, _height: u32) {}

    /// Before the device goes, every frame done: Vulkan saves its pipeline
    /// cache.
    fn close(_kept: &mut Self::Kept, _device: &<Self::B as Backend>::Device) {}

    /// Whether `e` says the driver gave the device up (a GPU fault or
    /// reset), so nothing on it works again.
    #[must_use]
    fn device_lost(_e: &anyhow::Error) -> bool {
        false
    }

    /// Whether `e` says GPU memory ran out, so giving some back may help.
    #[must_use]
    fn out_of_memory(_e: &anyhow::Error) -> bool {
        false
    }
}

/// What the device can do, as far as the renderer asks.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The largest 2D texture side.
    pub max_texture_side: u32,
    /// The samplers one shader stage reads.
    pub max_stage_samplers: u32,
    /// The colour targets one pass draws into.
    pub max_color_attachments: u32,
    /// Each colour target blends its own way: a shader pack's gbuffers
    /// draw.
    pub independent_blend: bool,
}

/// What a platform's bring-up hands the renderer.
pub struct Started<P: Platform> {
    pub device: <P::B as Backend>::Device,
    /// [`MAX_FRAMES_IN_FLIGHT`](crate::MAX_FRAMES_IN_FLIGHT) of them.
    pub frames: <P::B as Backend>::Frames,
    /// With no swapchain before the first acquire.
    pub presenter: <P::B as Backend>::Presenter,
    pub info: DeviceInfo,
    pub limits: Limits,
    /// The depth buffer's format.
    pub depth_format: Format,
    /// The SDR format the window shows.
    pub surface_format: Format,
    /// Where meshes go: VRAM the CPU maps, or VRAM through staging.
    pub mesh_memory: Memory,
    pub timer: P::Timer,
    pub kept: P::Kept,
}
