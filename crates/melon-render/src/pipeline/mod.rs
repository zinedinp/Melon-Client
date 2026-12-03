//! Renderer pipelines, kept separate: [`sky`] (3D cubemap), [`world`], [`blur`] and
//! [`compose`].

pub(crate) mod blur;
pub(crate) mod cache;
pub(crate) mod compose;
pub(crate) mod sky;
pub(crate) mod world;

pub(crate) use melon_base::gfx::vulkan::pipeline::*;

/// The layout of a pipeline made through majestix-vk's neutral path, for
/// what still binds and pushes by hand.
///
/// # Panics
///
/// Never: those pipelines have one.
pub(crate) fn layout_of(pipeline: majestix_vk::Pipeline) -> majestix_vk::PipelineLayout {
    pipeline.layout().expect("made with a layout")
}
