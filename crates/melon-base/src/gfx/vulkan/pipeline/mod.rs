//! [`gfx::pipeline`](crate::gfx::pipeline) on Vulkan, and the GUI's [`ui`] pipeline.

pub mod ui;

use ash::vk;
use majestix_vk::Vulkan;

pub use crate::gfx::pipeline::{Attribute, Formats, added};
/// The stages a neutral pipeline's push constants reach: what every push
/// through [`Pass::layout`] names.
pub use majestix_vk::backend::STAGES as PUSH_STAGES;

pub type PipelineDesc<'a> = crate::gfx::pipeline::PipelineDesc<'a, Vulkan>;

/// A built pipeline and its layout.
#[derive(Clone, Copy)]
pub struct Pass {
    pub layout: majestix_vk::PipelineLayout,
    pub pipeline: majestix_vk::Pipeline,
}

impl Pass {
    /// `desc`'s pipeline, for every target of `formats`; the device keeps
    /// the layout.
    ///
    /// # Errors
    ///
    /// Out of memory, or shaders the driver refuses.
    ///
    /// # Panics
    ///
    /// Never: pipelines made here have a layout.
    pub fn new(
        device: &majestix_vk::Device,
        formats: Formats,
        desc: &PipelineDesc<'_>,
    ) -> anyhow::Result<Self> {
        let pipeline = desc.create(device, formats)?;
        let layout = pipeline.layout().expect("made with a layout");
        Ok(Self { layout, pipeline })
    }

    /// Destroyed once the frames that bound it are done.
    pub fn retire(&self, device: &majestix_vk::Device) {
        device.retire(self.pipeline);
    }
}

/// `color` and `depth` by their neutral names.
///
/// # Errors
///
/// For a format majestix-core doesn't name.
pub fn formats(color: vk::Format, depth: Option<vk::Format>) -> anyhow::Result<Formats> {
    let name = |f| {
        majestix_vk::format::to_desc(f).ok_or_else(|| anyhow::anyhow!("no neutral name for {f:?}"))
    };
    Ok(Formats {
        color: name(color)?,
        depth: depth.map(name).transpose()?,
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

/// `data` as push-constant bytes.
///
/// # Panics
///
/// When `data` isn't `size` bytes.
#[must_use]
pub fn push_constant_bytes(data: &[f32], size: u32) -> &[u8] {
    let bytes = numerobis::elem::as_bytes(data);
    assert_eq!(bytes.len(), size as usize);
    bytes
}
