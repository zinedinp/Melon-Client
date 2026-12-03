//! Renderer pipelines, kept separate: [`sky`] (3D cubemap), [`world`], [`blur`] and
//! [`compose`].

pub(crate) mod blur;
pub(crate) mod cache;
pub(crate) mod compose;
pub(crate) mod sky;
pub(crate) mod world;

pub(crate) use melon_base::gfx::vulkan::pipeline::*;

