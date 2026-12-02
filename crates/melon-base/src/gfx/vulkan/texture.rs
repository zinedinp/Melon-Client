//! [`gfx::texture`](crate::gfx::texture) on Vulkan, for the pipelines made by hand.

use majestix_vk::{DescriptorSetLayout, Vulkan};

use crate::gfx::texture;

pub use texture::LAYOUT;

pub type Texture = texture::Texture<Vulkan>;
pub type Uploader<'a> = texture::Uploader<'a, Vulkan>;

/// The texture set's layout, as the sets are made with: the device keeps it.
///
/// # Errors
///
/// Out of memory.
pub fn create_set_layout(device: &majestix_vk::Device) -> anyhow::Result<DescriptorSetLayout> {
    Ok(device.set_layout(&LAYOUT)?)
}
