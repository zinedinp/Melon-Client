//! The long-lived pools and buffers: samplers, per-frame sync, UI vertices,
//! the sky cube and the empty texture and swapchain state.

use ash::vk;

use crate::SwapchainFlag;
use crate::{
    DepthImage, FrameWaits, Frames, SkyCube, Swapchain, Textures, create_sampler, pipeline,
};
use majestix_vk::{Sampler, Staging};
use melon_base::gfx::TextureId;
use melon_core::bits::Bits;

/// The samplers every texture picks from.
pub(super) struct Samplers {
    pub nearest: Sampler,
    pub mipmap: Sampler,
    pub linear: Sampler,
    pub repeat: Sampler,
    pub linear_repeat: Sampler,
}

pub(super) fn create_samplers(device: &majestix_vk::Device) -> anyhow::Result<Samplers> {
    const NEAREST: vk::Filter = vk::Filter::NEAREST;
    const LINEAR: vk::Filter = vk::Filter::LINEAR;
    use vk::SamplerAddressMode as Address;
    let clamp = Address::CLAMP_TO_EDGE;
    Ok(Samplers {
        nearest: create_sampler(device, NEAREST, false, clamp)?,
        mipmap: create_sampler(device, NEAREST, true, clamp)?,
        linear: create_sampler(device, LINEAR, false, clamp)?,
        repeat: create_sampler(device, NEAREST, false, Address::REPEAT)?,
        linear_repeat: create_sampler(device, LINEAR, false, Address::REPEAT)?,
    })
}

/// No textures yet; [`Textures::white`] is set once the renderer exists.
/// Rewrites stage through `update_staging`.
pub(super) fn textures(samplers: &Samplers, update_staging: Staging) -> Textures {
    Textures {
        list: Vec::new(),
        cubemaps: Vec::new(),
        pending_inits: Vec::new(),
        pending_init_bytes: 0,
        pending_updates: Vec::new(),
        update_staging,
        white: TextureId(0),
        nearest_sampler: samplers.nearest,
        mipmap_sampler: samplers.mipmap,
        linear_sampler: samplers.linear,
        repeat_sampler: samplers.repeat,
        linear_repeat_sampler: samplers.linear_repeat,
        free: Vec::new(),
        reuse: std::collections::VecDeque::default(),
        tracked: None,
    }
}

/// The frames' bookkeeping.
pub(super) fn create_frames() -> Frames {
    Frames {
        current: 0,
        last_waits: FrameWaits::default(),
        applied_post_effects: Vec::new(),
    }
}

/// The skybox's cube, uploaded once.
pub(super) fn create_sky_cube(
    device: &majestix_vk::Device,
    queue: &majestix_vk::Queue,
) -> anyhow::Result<SkyCube> {
    let cube = &pipeline::sky::CUBE_VERTICES;
    let desc = majestix_vk::BufferDesc::new(
        std::mem::size_of_val(cube) as u64,
        vk::BufferUsageFlags::VERTEX_BUFFER,
        majestix_vk::MemoryUse::Device,
    );
    Ok(SkyCube(device.create_buffer_init(queue, &desc, cube)?))
}

/// No swapchain yet: the first frame's acquire makes it, for `window`.
pub(super) fn swapchain(
    window: vk::Extent2D,
    format: vk::Format,
    depth_format: vk::Format,
    can_copy: bool,
) -> Swapchain {
    Swapchain {
        window,
        extent: window,
        flags: Bits::NONE
            .with(SwapchainFlag::Vsync, true)
            .with(SwapchainFlag::CanCopy, can_copy)
            .with(SwapchainFlag::DepthSampled, false)
            .with(SwapchainFlag::DynamicHdr, false),
        requested: None,
        present_mode: numerobis::vulkan::swapchain::PresentMode::Fifo,
        images: Vec::new(),
        views: Vec::new(),
        format,
        depth_format,
        depth: DepthImage::default(),
        targets: Vec::new(),
        rest: vk::ImageLayout::PRESENT_SRC_KHR,
        ui_target: None,
        outputs: vec![numerobis::vulkan::swapchain::Output::Sdr(
            numerobis::vulkan::swapchain::Encoding::Unorm,
        )],
    }
}
