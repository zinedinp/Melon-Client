//! Which draws run: gathered on the CPU, expanded and occlusion-culled on the GPU.

pub mod expand;
pub(crate) mod indirect;
pub(crate) mod occlusion;

/// The terrain's multi-draws, their expansion and occlusion culling.
pub(crate) struct Cull<B: majestix_core::backend::Backend = majestix_vk::Vulkan> {
    /// The buffers of the terrain's multi-draws; `None` when the device can't draw indirect.
    pub(crate) indirect: Option<indirect::DrawBuffers<B>>,
    /// Occlusion culling of those multi-draws; `None` without them, or when turned off.
    pub(crate) occlusion: Option<occlusion::Occlusion<B>>,
    /// Their expansion per visible section on the GPU; `None` without them, or when turned off.
    pub(crate) expand: Option<expand::Expand<B>>,
}
