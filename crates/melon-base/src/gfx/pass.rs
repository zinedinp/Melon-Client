//! The layout moves around a pass. majestix-vk's passes make none: their
//! attachments sit in `ATTACHMENT_OPTIMAL` while drawn, and these barriers
//! bring them there from where they rest between passes, and back.

use ash::vk;
use majestix_vk::{Image, ImageBarrier, Scope};

/// Where a pass's attachments are while it draws (lowered to the colour or
/// depth layout on the Vulkan 1.0 route).
pub const ATTACHMENT: vk::ImageLayout = vk::ImageLayout::ATTACHMENT_OPTIMAL;

/// A pass's colour reads and writes.
pub const COLOR: Scope = Scope::new(
    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw(),
    ),
);

/// A pass's depth tests and writes.
pub const DEPTH: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw(),
    ),
);

/// What may have touched an image a pass takes up: another pass, a copy
/// or blit, a shader that sampled it (what a render pass's dependency
/// from outside covered).
pub(crate) const BEFORE: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT.as_raw()
            | vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw()
            | vk::PipelineStageFlags2::COMPUTE_SHADER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw()
            | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw()
            | vk::AccessFlags2::TRANSFER_WRITE.as_raw(),
    ),
);

/// Whatever comes after a pass, which waits for its writes (a later
/// barrier narrows it).
pub const AFTER: Scope = Scope::new(
    vk::PipelineStageFlags2::ALL_COMMANDS,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::MEMORY_READ.as_raw() | vk::AccessFlags2::MEMORY_WRITE.as_raw(),
    ),
);

/// `image`, a colour attachment resting in `rest` (`UNDEFINED` when the
/// pass doesn't load it), into [`ATTACHMENT`].
#[must_use]
pub fn color_in(image: Image, rest: vk::ImageLayout) -> ImageBarrier {
    ImageBarrier::whole(image, BEFORE, COLOR, rest, ATTACHMENT)
}

/// `image`'s colour back to `rest` once the pass is done, for `next`.
#[must_use]
pub fn color_out(image: Image, rest: vk::ImageLayout, next: Scope) -> ImageBarrier {
    ImageBarrier::whole(image, COLOR, next, ATTACHMENT, rest)
}

/// `image`, a depth attachment resting in `rest`, into [`ATTACHMENT`].
#[must_use]
pub fn depth_in(image: Image, rest: vk::ImageLayout) -> ImageBarrier {
    ImageBarrier::whole(image, BEFORE, DEPTH, rest, ATTACHMENT)
}

/// `image`'s depth back to `rest` once the pass is done, for `next`.
#[must_use]
pub fn depth_out(image: Image, rest: vk::ImageLayout, next: Scope) -> ImageBarrier {
    ImageBarrier::whole(image, DEPTH, next, ATTACHMENT, rest)
}
