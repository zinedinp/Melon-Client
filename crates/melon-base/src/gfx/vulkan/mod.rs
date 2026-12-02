//! The 2D base on Vulkan: device, textures, the UI pipeline. The client's
//! Vulkan renderer is built from these parts.
//!
//! Vulkan 1.0 is the floor; [`api`] picks the version, [`features`] the
//! faster paths a newer one or an extension adds.
//!
//! Every `unsafe` block leans on three rules: each Vulkan handle is made by the
//! one device and outlives its uses; nothing a frame in flight reads is changed
//! or destroyed before that frame's fence (or a device wait); a command buffer
//! is recorded by one thread at a time.

pub mod api;
pub mod device;
pub mod device_info;
pub mod device_pick;
pub mod features;
pub mod gui_uniforms;
pub mod instance;
pub mod loader;
pub mod pass;
pub mod pipeline;
mod renderer2d;
pub mod residency;
pub mod texture;
pub mod texture_update;
pub mod ui_vertices;
pub mod vk_util;

pub use device_info::read_device_info;
pub(crate) use renderer2d::Vulkan2d;
pub use vk_util::{
    PassStart, choose_surface_format, create_depth_image, create_sampler, debug_callback,
    find_depth_format,
};
