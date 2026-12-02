//! [`gfx::texture_update`](crate::gfx::texture_update) on Vulkan, with the
//! upload that goes in a submit of its own.

use ash::vk;
use majestix_vk::{Queue, Vulkan};

use crate::gfx::texture_update;

pub use texture_update::{prepare, record};

pub type PendingInit = texture_update::PendingInit<Vulkan>;
pub type PendingUpdate = texture_update::PendingUpdate<Vulkan>;

/// The regions of `init`'s parts, their pixels one after another from
/// offset 0.
fn regions(init: &PendingInit) -> Vec<vk::BufferImageCopy> {
    let mut offset = 0;
    init.parts
        .iter()
        .map(|(layer, level, image)| {
            let (width, height) = image.dimensions();
            let region = vk::BufferImageCopy::default()
                .buffer_offset(offset)
                .image_subresource(vk::ImageSubresourceLayers {
                    aspect_mask: vk::ImageAspectFlags::COLOR,
                    mip_level: *level,
                    base_array_layer: *layer,
                    layer_count: 1,
                })
                .image_extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                });
            offset += image.as_raw().len() as u64;
            region
        })
        .collect()
}

/// Uploads `inits` at once, waiting for just that submit: a burst too big
/// for the frame's staging buffer (the block atlas while loading).
///
/// # Errors
///
/// Out of memory, or the device is lost.
pub fn submit_now(
    device: &majestix_vk::Device,
    queue: &Queue,
    inits: &[PendingInit],
) -> anyhow::Result<()> {
    let regions: Vec<_> = inits.iter().map(regions).collect();
    let bytes: Vec<Vec<u8>> = inits
        .iter()
        .map(|i| {
            i.parts
                .iter()
                .flat_map(|(_, _, p)| p.as_raw())
                .copied()
                .collect()
        })
        .collect();
    let uploads: Vec<_> = inits
        .iter()
        .zip(&bytes)
        .zip(&regions)
        .filter(|((i, _), _)| device.is_live(&i.texture.image()))
        .map(|((i, b), r)| (i.texture.image(), b.as_slice(), r.as_slice()))
        .collect();
    Ok(device.upload_images(queue, &uploads, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)?)
}
