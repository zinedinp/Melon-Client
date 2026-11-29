//! Post effect chains (`assets/minecraft/post_effect/<id>.json`).

pub(crate) mod blur;
pub mod config;
pub(crate) mod gpu;
pub mod load;
pub mod pack_outline;
pub mod pack_shaders;
pub(super) mod record;
pub use gpu::ChainSource;
pub mod shader;
pub mod uniform;
