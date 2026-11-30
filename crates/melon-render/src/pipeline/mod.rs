//! Renderer pipelines, kept separate: [`sky`] (3D cubemap), [`world`], [`blur`] and
//! [`compose`].

pub mod blur;
pub(crate) mod cache;
pub mod compose;
pub mod sky;
pub mod world;

pub use melon_base::gfx::pipeline::*;
