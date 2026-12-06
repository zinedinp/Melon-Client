//! The long-lived pools and buffers: samplers, per-frame sync, UI vertices,
//! the sky cube and the empty texture and swapchain state.

use crate::SwapchainFlag;
use crate::{FrameWaits, Frames, Swapchain, Textures};
use majestix_core::backend::{Backend, Device as _};
use majestix_core::desc::{AddressMode, Extent, Filter, Format, SamplerDesc};
use melon_base::gfx::TextureId;
use melon_core::bits::Bits;

/// The samplers every texture picks from.
pub(super) struct Samplers<B: Backend> {
    pub nearest: B::Sampler,
    pub mipmap: B::Sampler,
    pub linear: B::Sampler,
    pub repeat: B::Sampler,
    pub linear_repeat: B::Sampler,
}

/// A sampler filtering with `filter`, addressing with `address`; between
/// levels linearly when `mipmapped`, else only level 0.
fn sampler(filter: Filter, mipmapped: bool, address: AddressMode) -> SamplerDesc {
    let (mipmap, max_lod) = if mipmapped {
        (Filter::Linear, 1000.0)
    } else {
        (Filter::Nearest, 0.0)
    };
    SamplerDesc {
        mag: filter,
        min: filter,
        mipmap,
        address: [address; 3],
        min_lod: 0.0,
        max_lod,
        anisotropy: None,
        compare: None,
    }
}

pub(super) fn create_samplers<B: Backend>(device: &B::Device) -> anyhow::Result<Samplers<B>> {
    use AddressMode::{ClampToEdge as Clamp, Repeat};
    use Filter::{Linear, Nearest};
    let made = |desc: SamplerDesc| device.create_sampler(&desc);
    Ok(Samplers {
        nearest: made(sampler(Nearest, false, Clamp))?,
        mipmap: made(sampler(Nearest, true, Clamp))?,
        linear: made(sampler(Linear, false, Clamp))?,
        repeat: made(sampler(Nearest, false, Repeat))?,
        linear_repeat: made(sampler(Linear, false, Repeat))?,
    })
}

/// No textures yet; [`Textures::white`] is set once the renderer exists.
/// Rewrites stage through `update_staging`.
pub(super) fn textures<B: Backend>(
    samplers: &Samplers<B>,
    update_staging: B::Staging,
) -> Textures<B> {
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
        hidden: 0,
        trimmed: None,
    }
}

/// No swapchain yet: the first frame's acquire makes it, for `window`.
pub(super) fn swapchain<B: Backend>(
    window: Extent,
    format: Format,
    depth_format: Format,
    can_copy: bool,
) -> Swapchain<B> {
    Swapchain {
        window,
        extent: window,
        flags: Bits::NONE
            .with(SwapchainFlag::Vsync, true)
            .with(SwapchainFlag::CanCopy, can_copy)
            .with(SwapchainFlag::DepthSampled, false),
        requested: None,
        present_mode: crate::output::PresentMode::Fifo,
        images: Vec::new(),
        format,
        depth_format,
        depth: None,
        targets: Vec::new(),
        mains: Vec::new(),
        ui_layer: None,
    }
}
