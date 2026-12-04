//! Where the frame draws into: the scene's passes, the swapchain's targets
//! and pictures.

pub(crate) mod picture;
pub(crate) mod scene;
pub(crate) mod swapchain;

use majestix_core::backend::{Backend, Device as _};
use majestix_core::desc::{Extent, Format, Priority, TextureDesc, TextureUsage};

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
