//! Small Vulkan helpers.

use ash::vk;
use miraculix::cast::Cast;
use numerobis::vulkan::format::{self, Depth};
use numerobis::vulkan::swapchain::{self, Encoding, SurfaceFormat};
use std::ffi::CStr;

/// A sampler filtering with `filter`, between levels too when
/// `mipmapped`, addressing with `address`.
///
/// # Errors
///
/// Out of memory.
pub fn create_sampler(
    device: &majestix_vk::Device,
    filter: vk::Filter,
    mipmapped: bool,
    address: vk::SamplerAddressMode,
) -> anyhow::Result<majestix_vk::Sampler> {
    let (mode, max_lod) = if mipmapped {
        (vk::SamplerMipmapMode::LINEAR, vk::LOD_CLAMP_NONE)
    } else {
        (vk::SamplerMipmapMode::NEAREST, 0.0)
    };
    Ok(device.create_sampler(
        &vk::SamplerCreateInfo::default()
            .mag_filter(filter)
            .min_filter(filter)
            .mipmap_mode(mode)
            .address_mode_u(address)
            .address_mode_v(address)
            .address_mode_w(address)
            .max_lod(max_lod),
    )?)
}

/// A UNORM format, as vanilla's GL framebuffer stores colour (an `_SRGB` one
/// would encode it a second time), by numerobis's order.
///
/// # Errors
///
/// When the surface's formats can't be read or there are none.
pub fn choose_surface_format(
    presenter: &majestix_vk::Presenter,
) -> anyhow::Result<vk::SurfaceFormatKHR> {
    let formats = presenter.surface_formats()?;
    let offered: Vec<SurfaceFormat> = formats
        .iter()
        .map(|f| SurfaceFormat {
            format: f.format.as_raw().wrapping_as::<u32>(),
            color_space: f.color_space.as_raw().wrapping_as::<u32>(),
        })
        .collect();
    let chosen = swapchain::surface_format(&offered, Encoding::Unorm)
        .ok_or_else(|| anyhow::anyhow!("the surface offers no format"))?;
    Ok(vk::SurfaceFormatKHR {
        format: vk::Format::from_raw(chosen.format.wrapping_as::<i32>()),
        color_space: vk::ColorSpaceKHR::from_raw(chosen.color_space.wrapping_as::<i32>()),
    })
}

/// How a frame's render pass starts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PassStart {
    /// Clears colour and depth: the scene.
    Clear,
    /// Paints over every pixel itself (the blur's last draw), so nothing is cleared.
    Overwrite,
    /// The scene's pass when a post chain follows.
    SceneSplit,
    /// What follows a post chain.
    Resume,
    /// terrain's occlusion culling: loads the scene and keeps
    /// its depth for a post chain to read, as [`Self::SceneSplit`] does.
    ResumeKeep,
    /// A [`super::PictureDraw`]'s own target: clears, and leaves the colour
    /// as an attachment for the barrier that hands it to the UI.
    Picture,
}

/// The depth format: numerobis's first candidate shaders can also sample,
/// else the first the device can attach at all.
///
/// # Errors
///
/// When the device can attach none of the depth formats.
pub fn find_depth_format(device: &majestix_vk::Device) -> anyhow::Result<vk::Format> {
    let optimal = |raw: u32| {
        let format = vk::Format::from_raw(raw.wrapping_as::<i32>());
        device
            .format_properties(format)
            .optimal_tiling_features
            .as_raw()
    };
    let sampled = Depth {
        stencil: false,
        sampled: true,
    };
    format::depth(sampled, optimal)
        .or_else(|| format::depth(Depth::default(), optimal))
        .map(|raw| vk::Format::from_raw(raw.wrapping_as::<i32>()))
        .ok_or_else(|| anyhow::anyhow!("no supported depth buffer format"))
}

/// The aspects of a view of all of `format`: depth, and stencil when it has one.
#[must_use]
pub fn aspect_mask(format: vk::Format) -> vk::ImageAspectFlags {
    vk::ImageAspectFlags::from_raw(format::aspect_mask(format.as_raw().wrapping_as::<u32>()))
}

/// A depth image and its view; `sampled` lets shaders read it. One nothing
/// samples is transient: tilers may never back it.
///
/// # Errors
///
/// Out of memory.
pub fn create_depth_image(
    device: &majestix_vk::Device,
    format: vk::Format,
    extent: vk::Extent2D,
    sampled: bool,
) -> anyhow::Result<(majestix_vk::Image, majestix_vk::ImageView)> {
    let mut desc = majestix_vk::ImageDesc::d2(
        format,
        extent.width,
        extent.height,
        if sampled {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT | vk::ImageUsageFlags::SAMPLED
        } else {
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT
        },
    );
    if !sampled {
        desc.memory = majestix_vk::MemoryUse::Transient;
    }
    // Read every frame: the last to page out.
    desc.priority = majestix_vk::Priority::High;
    let image = device.create_image(&desc)?;
    match device.create_image_view(&majestix_vk::ViewDesc::d2(image)) {
        Ok(view) => Ok((image, view)),
        Err(e) => {
            device.retire(image);
            Err(e.into())
        }
    }
}

/// The debug messenger's callback: the validation layer's warnings and errors to the log.
///
/// # Safety
///
/// Only the Vulkan loader calls it, with a valid `data`.
pub unsafe extern "system" fn debug_callback(
    _severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _types: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT,
    _user_data: *mut std::ffi::c_void,
) -> vk::Bool32 {
    // SAFETY: Vulkan's fixed-size name arrays are NUL-terminated.
    let message = unsafe { CStr::from_ptr((*data).p_message) }.to_string_lossy();
    crate::warn!("[vulkan] {message}");
    vk::FALSE
}
