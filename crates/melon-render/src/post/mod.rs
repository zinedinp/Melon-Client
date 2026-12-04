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

use std::path::Path;

use crate::{GuiShader, Platform, Renderer};

impl<P: Platform> Renderer<P> {
    /// The GUI shaders the active resource packs replace, built for `P`.
    #[must_use]
    pub fn pack_gui_shaders(assets_root: &Path) -> Vec<GuiShader<P::B>> {
        pack_shaders::compile(assets_root, P::pack_source)
    }

    /// The packs' `core/rendertype_outline`, built for `P`.
    ///
    /// # Errors
    ///
    /// When the pack's shader doesn't compile.
    pub fn pack_outline_shader(
        assets_root: &Path,
    ) -> anyhow::Result<Option<pack_outline::Shader<P::B>>> {
        pack_outline::compile(assets_root, P::pack_source)
    }

    /// Every post chain the packs have, and the outline blit's shaders,
    /// built for `P`.
    #[must_use]
    pub fn pack_post_chains(assets_root: &Path) -> load::Loaded<P::B> {
        load::load(assets_root, P::pack_source)
    }
}
