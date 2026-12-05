//! The textures the GUI loads and frees, whichever platform draws them.

use image::RgbaImage;
use melon_assets::assets::Assets;
use melon_base::gfx::TextureId;

use crate::{CubeMapId, Platform, Renderer};

/// The renderer's textures, for code that doesn't name the platform.
pub trait Resources {
    /// The white texture.
    fn white_texture(&self) -> TextureId;

    /// [`Renderer::asset_texture`].
    ///
    /// # Errors
    ///
    /// When no pack has the texture, it doesn't decode, or the upload fails.
    fn asset_texture(&mut self, assets: &Assets, identifier: &str) -> anyhow::Result<TextureId>;

    /// [`Renderer::load_texture`].
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId>;

    /// [`Renderer::load_texture_linear`].
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    fn load_texture_linear(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId>;

    /// [`Renderer::load_texture_tiled`].
    ///
    /// # Errors
    ///
    /// When the image can't be allocated or uploaded.
    fn load_texture_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId>;

    /// [`Renderer::update_texture`].
    fn update_texture(&mut self, texture: TextureId, level: u32, x: u32, y: u32, pixels: RgbaImage);

    /// [`Renderer::free_texture`].
    fn free_texture(&mut self, id: TextureId);

    /// [`Renderer::load_cubemap`].
    ///
    /// # Errors
    ///
    /// When the faces differ in size, or the image can't be allocated or uploaded.
    fn load_cubemap(&mut self, faces: &[RgbaImage; 6]) -> anyhow::Result<CubeMapId>;

    /// [`Renderer::free_cubemap`].
    fn free_cubemap(&mut self, id: CubeMapId);
}

impl<P: Platform> Resources for Renderer<P> {
    fn white_texture(&self) -> TextureId {
        Self::white_texture(self)
    }

    fn asset_texture(&mut self, assets: &Assets, identifier: &str) -> anyhow::Result<TextureId> {
        Self::asset_texture(self, assets, identifier)
    }

    fn load_texture(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        Self::load_texture(self, rgba)
    }

    fn load_texture_linear(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        Self::load_texture_linear(self, rgba)
    }

    fn load_texture_tiled(&mut self, rgba: &RgbaImage) -> anyhow::Result<TextureId> {
        Self::load_texture_tiled(self, rgba)
    }

    fn update_texture(
        &mut self,
        texture: TextureId,
        level: u32,
        x: u32,
        y: u32,
        pixels: RgbaImage,
    ) {
        Self::update_texture(self, texture, level, x, y, pixels);
    }

    fn free_texture(&mut self, id: TextureId) {
        Self::free_texture(self, id);
    }

    fn load_cubemap(&mut self, faces: &[RgbaImage; 6]) -> anyhow::Result<CubeMapId> {
        Self::load_cubemap(self, faces)
    }

    fn free_cubemap(&mut self, id: CubeMapId) {
        Self::free_cubemap(self, id);
    }
}
