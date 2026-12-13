//! Renderer pipelines, kept separate: [`sky`] (3D cubemap, the sky
//! occluder), [`world`], [`blur`], [`compose`] and [`blit`].

pub(crate) mod blit;
pub(crate) mod blur;
pub(crate) mod compose;
pub(crate) mod oit;
pub(crate) mod sky;
pub(crate) mod world;

pub(crate) use melon_base::gfx::pipeline::{Attribute, Formats, added, push_constant_bytes};
