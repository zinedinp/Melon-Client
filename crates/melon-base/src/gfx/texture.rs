//! GPU textures: 2D (UI sprites, font pages) and cubemaps (panorama).

use image::RgbaImage;
use majestix_core::backend::{Backend, Device, Resource};
use majestix_core::desc::{
    BindingKind, Dimension, Extent, Format, LayoutEntry, Priority, TextureDesc, TextureUsage,
};

use super::texture_update::PendingInit;

/// The texture set (set 0): one texture with its sampler.
pub const LAYOUT: [LayoutEntry; 1] = [LayoutEntry {
    binding: 0,
    kind: BindingKind::SampledTexture,
}];

/// A sampled texture and the set that binds it (set 0).
#[derive(Clone)]
pub struct Texture<B: Backend> {
    pub texture: B::Texture,
    pub set: B::BindSet,
    /// 1 plus the smaller levels below the full-size image.
    pub mip_levels: u32,
    /// The handles belong to another slot (a freed slot showing the white texture).
    pub shared: bool,
}

impl<B: Backend> Copy for Texture<B> where B::BindSet: Copy {}

impl<B: Backend> Texture<B> {
    /// Binds `texture` with `sampler` as a set of [`LAYOUT`].
    ///
    /// # Errors
    ///
    /// Out of memory; `texture` stays the caller's.
    pub fn new(
        device: &B::Device,
        texture: B::Texture,
        sampler: B::Sampler,
        mip_levels: u32,
    ) -> anyhow::Result<Self> {
        let set =
            device.create_bind_set(&LAYOUT, &[(0, Resource::Sampled { texture, sampler })])?;
        Ok(Self {
            texture,
            set,
            mip_levels,
            shared: false,
        })
    }

    /// Hands its handles to the retire queue, unless they are another
    /// slot's: destroyed once the frames that drew it are done.
    pub fn retire(self, device: &B::Device) {
        if !self.shared {
            device.retire_bind_set(self.set);
            device.retire_texture(self.texture);
        }
    }
}

/// What every texture upload needs, bundled so callers pass one value.
pub struct Uploader<'a, B: Backend> {
    pub device: &'a B::Device,
    pub sampler: B::Sampler,
    /// Usage beyond uploading and sampling, as `COPY_SRC` for a test that
    /// reads textures back.
    pub usage: TextureUsage,
}

impl<B: Backend> Uploader<'_, B> {
    /// A 2D texture of `rgba`, uploaded by the next frame.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn image_2d(&self, rgba: &RgbaImage) -> anyhow::Result<(Texture<B>, PendingInit<B>)> {
        self.upload(std::slice::from_ref(rgba), &[], Dimension::D2)
    }

    /// A 2D texture with its smaller levels, each half the size of the one before.
    ///
    /// # Errors
    ///
    /// Out of memory, or levels of the wrong size.
    pub fn image_2d_mipmapped(
        &self,
        rgba: &RgbaImage,
        mips: &[RgbaImage],
    ) -> anyhow::Result<(Texture<B>, PendingInit<B>)> {
        self.upload(std::slice::from_ref(rgba), mips, Dimension::D2)
    }

    /// Six equal-size faces in Vulkan cubemap order (+X, -X, +Y, -Y, +Z, -Z).
    ///
    /// # Errors
    ///
    /// Out of memory, or faces of different sizes.
    pub fn cubemap(&self, faces: &[RgbaImage; 6]) -> anyhow::Result<(Texture<B>, PendingInit<B>)> {
        self.upload(faces, &[], Dimension::Cube)
    }

    /// An `RGBA8` texture in device memory and its set, ready to bind; its
    /// pixels are the [`PendingInit`], to record before the first draw that
    /// samples it (nothing here waits for the GPU).
    fn upload(
        &self,
        layers: &[RgbaImage],
        mips: &[RgbaImage],
        dimension: Dimension,
    ) -> anyhow::Result<(Texture<B>, PendingInit<B>)> {
        let first = layers
            .first()
            .ok_or_else(|| anyhow::anyhow!("texture upload without image data"))?;
        let (width, height) = (first.width(), first.height());
        if layers
            .iter()
            .any(|l| l.width() != width || l.height() != height)
        {
            anyhow::bail!("texture layers differ in size");
        }
        if !mips.is_empty() && layers.len() != 1 {
            anyhow::bail!("mipmaps only for single-layer textures");
        }
        for (level, mip) in mips.iter().enumerate() {
            let shift = level + 1;
            if mip.dimensions() != ((width >> shift).max(1), (height >> shift).max(1)) {
                anyhow::bail!("mipmap level {shift} has the wrong size");
            }
        }
        let parts: Vec<(u32, u32, RgbaImage)> = layers
            .iter()
            .zip(0..)
            .map(|(image, layer)| (layer, 0, image.clone()))
            .chain(
                mips.iter()
                    .zip(1..)
                    .map(|(image, level)| (0, level, image.clone())),
            )
            .collect();
        let mip_levels = 1 + u32::try_from(mips.len())?;
        let texture = self.device.create_texture(&TextureDesc {
            format: Format::Rgba8Unorm,
            extent: Extent::new(width, height),
            mips: mip_levels,
            layers: u32::try_from(layers.len())?,
            dimension,
            usage: TextureUsage::COPY_DST | TextureUsage::SAMPLED | self.usage,
            priority: Priority::Normal,
            samples: 1,
        })?;
        // It goes again when the set fails (the VRAM taken by another program).
        let made = Texture::new(self.device, texture, self.sampler, mip_levels)
            .inspect_err(|_| self.device.retire_texture(texture))?;
        Ok((made, PendingInit { texture, parts }))
    }
}
