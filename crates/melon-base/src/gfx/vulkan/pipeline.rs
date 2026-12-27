//! [`gfx::pipeline`](crate::gfx::pipeline) on Vulkan.

use ash::vk;
use majestix_vk::Vulkan;

use super::vk_util::named;
pub use crate::gfx::pipeline::{Attribute, Formats, added};
/// The stages a neutral pipeline's push constants reach: what every push
/// through its layout names.
pub use majestix_vk::backend::STAGES as PUSH_STAGES;

pub type PipelineDesc<'a> = crate::gfx::pipeline::PipelineDesc<'a, Vulkan>;

/// `color` and `depth` by their neutral names.
///
/// # Errors
///
/// For a format majestix-core doesn't name.
pub fn formats(color: vk::Format, depth: Option<vk::Format>) -> anyhow::Result<Formats> {
    Ok(Formats {
        color: named(color)?,
        depth: depth.map(named).transpose()?,
        samples: 1,
    })
}

/// `<name>.spv`, which the crate's `build.rs` compiled into its `OUT_DIR`.
#[macro_export]
macro_rules! built_shader {
    ($name:literal) => {
        // SAFETY: `build.rs` compiles every shader with glslc for Vulkan 1.0
        // and checks it with spirv-val.
        unsafe {
            ::majestix_vk::Spirv::from_bytes(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/",
                $name,
                ".spv"
            )))
        }
    };
}
