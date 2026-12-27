//! Where the frame draws into: the scene's passes, the swapchain's targets,
//! the frame's own targets the terrain reads, and pictures.

pub(crate) mod inputs;
pub(crate) mod oit;
pub(crate) mod picture;
pub(crate) mod scene;
pub(crate) mod swapchain;

use majestix_core::backend::{Backend, Device as _};
use majestix_core::desc::{Extent, Format, Priority, TextureDesc, TextureUsage};

/// How a frame's render pass starts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PassStart {
    /// Clears colour and depth: the scene.
    Clear,
    /// Paints over every pixel itself (the blur's last draw), so nothing is cleared.
    Overwrite,
    /// The scene's pass when a post chain follows.
    SceneSplit,
    /// What follows a post chain.
    Resume,
    /// Draws over what the image holds, without the depth: the UI after a pack's menu blur.
    Over,
    /// terrain's occlusion culling: loads the scene and keeps
    /// its depth for a post chain to read, as [`Self::SceneSplit`] does.
    ResumeKeep,
    /// A [`crate::PictureDraw`]'s own target: clears, and leaves the colour
    /// as an attachment for the barrier that hands it to the UI.
    Picture,
}

/// A depth buffer of `format` and `extent`: transient unless shaders read
/// it (`sampled`).
///
/// # Errors
///
/// Out of memory.
pub(crate) fn depth_texture<B: Backend>(
    device: &B::Device,
    format: Format,
    extent: Extent,
    sampled: bool,
) -> anyhow::Result<B::Texture> {
    let other = if sampled {
        TextureUsage::SAMPLED
    } else {
        TextureUsage::TRANSIENT
    };
    Ok(device.create_texture(&TextureDesc {
        // Read every frame: the last to page out.
        priority: Priority::High,
        ..TextureDesc::d2(
            format,
            extent.width,
            extent.height,
            TextureUsage::DEPTH_TARGET | other,
        )
    })?)
}
