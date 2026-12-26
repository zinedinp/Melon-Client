//! The UI shaders, as each backend takes them: SPIR-V for Vulkan, GLSL
//! from SPIRV-Cross for GL, DXIL for Direct3D 12 and DXBC for 11
//! (`build.rs`). Each backend's module implements [`UiShaders`].

use majestix_core::backend::Backend;

/// One of the UI's shader stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiShader {
    /// `ui.vert`: GUI pixel coordinates to clip space.
    Vertex,
    /// `ui.frag`: texture times vertex colour.
    Fragment,
    /// `ui_glint.frag`: item icons with the enchantment glint.
    GlintFragment,
}

/// A backend with the UI's shaders in its own form.
pub trait UiShaders: Backend {
    /// `shader` for `device` (GL picks desktop or ES GLSL by its context).
    fn ui_shader(device: &Self::Device, shader: UiShader) -> &'static Self::ShaderCode;
}
