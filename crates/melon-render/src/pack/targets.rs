//! A pack's images: its colour buffers, two images each for the
//! ping-pong (`melon_shaderpack::optifine::flip`), the depth copies, the
//! image `final` draws into, and what stands in for what isn't drawn yet.

use image::RgbaImage;
use majestix_core::backend::{Backend, Device as _};
use majestix_core::desc::{Extent, Format, TextureDesc, TextureUsage};
use melon_base::gfx::texture_update::PendingInit;

use melon_shaderpack::ir::{CompiledPack, CustomTexture};

use super::format::Numeric;

/// One of a buffer's two images: passes sample every mip and draw into
/// the first.
pub(crate) struct Half<B: Backend> {
    pub texture: B::Texture,
}

/// A colour buffer's format and what it needs.
#[derive(Clone, Copy)]
pub(crate) struct BufferFormat {
    pub format: Format,
    pub numeric: Numeric,
    /// Mip levels are made before some pass samples it.
    pub mipmapped: bool,
    /// The format filters linearly.
    pub linear: bool,
    /// How it is cleared at the start of each frame, if it is.
    pub clear: Option<Clear>,
}

/// A buffer's clear.
#[derive(Clone, Copy)]
pub(crate) enum Clear {
    /// A colour; integer formats take it converted, saturating.
    Color([f32; 4]),
    /// The frame's fog colour, as vanilla clears the frame (`gcolor`).
    Fog,
}

pub(crate) struct Buffer<B: Backend> {
    pub format: BufferFormat,
    pub halves: [Half<B>; 2],
}

/// The mips of a `width` × `height` image down to 1 × 1.
pub(crate) fn mip_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

pub(crate) fn retire_half<B: Backend>(device: &B::Device, half: &Half<B>) {
    device.retire_texture(half.texture);
}

/// A colour image of `format` at `extent`, with every mip when `mipmapped`.
pub(crate) fn make_half<B: Backend>(
    device: &B::Device,
    format: &BufferFormat,
    extent: Extent,
) -> anyhow::Result<Half<B>> {
    let mut desc = TextureDesc::d2(
        format.format,
        extent.width,
        extent.height,
        TextureUsage::COLOR_TARGET
            | TextureUsage::SAMPLED
            | TextureUsage::COPY_DST
            | TextureUsage::COPY_SRC,
    );
    if format.mipmapped {
        desc.mips = mip_count(extent.width, extent.height);
    }
    Ok(Half {
        texture: device.create_texture(&desc)?,
    })
}

impl<B: Backend> Buffer<B> {
    pub(crate) fn new(
        device: &B::Device,
        format: BufferFormat,
        extent: Extent,
    ) -> anyhow::Result<Self> {
        let first = make_half(device, &format, extent)?;
        match make_half(device, &format, extent) {
            Ok(second) => Ok(Self {
                format,
                halves: [first, second],
            }),
            Err(e) => {
                retire_half(device, &first);
                Err(e)
            }
        }
    }

    pub(crate) fn retire(self, device: &B::Device) {
        for half in &self.halves {
            retire_half(device, half);
        }
    }
}

/// A depth image packs sample (`depthtex*`) and passes draw into.
pub(crate) struct Depth<B: Backend> {
    pub texture: B::Texture,
}

impl<B: Backend> Depth<B> {
    pub(crate) fn new(device: &B::Device, format: Format, extent: Extent) -> anyhow::Result<Self> {
        let texture = device.create_texture(&TextureDesc::d2(
            format,
            extent.width,
            extent.height,
            TextureUsage::DEPTH_TARGET
                | TextureUsage::SAMPLED
                | TextureUsage::COPY_SRC
                | TextureUsage::COPY_DST,
        ))?;
        Ok(Self { texture })
    }

    pub(crate) fn retire(self, device: &B::Device) {
        device.retire_texture(self.texture);
    }
}

/// A colour image a pass draws into and the compose samples.
pub(crate) struct Plain<B: Backend> {
    pub texture: B::Texture,
}

impl<B: Backend> Plain<B> {
    pub(super) fn new(
        device: &B::Device,
        format: Format,
        extent: Extent,
        usage: TextureUsage,
    ) -> anyhow::Result<Self> {
        let texture = device.create_texture(&TextureDesc::d2(
            format,
            extent.width,
            extent.height,
            usage | TextureUsage::SAMPLED,
        ))?;
        Ok(Self { texture })
    }

    /// `pixels` (RGBA8, the first row first), copied in by the next frame
    /// (its [`PendingInit`]) before anything samples it. The first row is
    /// row 0, as GL's loaders upload a PNG.
    pub(super) fn upload(
        device: &B::Device,
        pixels: RgbaImage,
    ) -> anyhow::Result<(Self, PendingInit<B>)> {
        let made = Self::new(
            device,
            Format::Rgba8Unorm,
            Extent::new(pixels.width(), pixels.height()),
            TextureUsage::COPY_DST,
        )?;
        let init = PendingInit {
            texture: made.texture,
            parts: vec![(0, 0, pixels)],
        };
        Ok((made, init))
    }

    pub(super) fn retire(self, device: &B::Device) {
        device.retire_texture(self.texture);
    }
}

/// `noisetex` (the pack's `texture.noise`, else random colours) and the
/// other textures the pack brings, by their index in
/// [`CompiledPack::textures`].
pub(crate) struct PackTextures<B: Backend> {
    pub noise: Plain<B>,
    pub custom: Vec<(usize, Plain<B>)>,
}

impl<B: Backend> PackTextures<B> {
    /// The textures, and their pixels for the next frame to copy in.
    pub(super) fn new(
        device: &B::Device,
        pack: &CompiledPack,
    ) -> anyhow::Result<(Self, Vec<PendingInit<B>>)> {
        let mut noise = None;
        let mut custom: Vec<(usize, Plain<B>)> = Vec::new();
        let mut inits = Vec::new();
        let made = (|| -> anyhow::Result<()> {
            for (i, texture) in pack.textures.iter().enumerate() {
                let Some(image) = melon_assets::assets::decode_png(&texture.bytes) else {
                    melon_base::warn!(
                        "Shader pack: {} for {} isn't a readable PNG, left out",
                        texture.path,
                        texture.sampler
                    );
                    continue;
                };
                let (plain, init) = Plain::upload(device, image)?;
                inits.push(init);
                if texture.stage.is_none() && texture.sampler == "noisetex" {
                    if let Some(old) = noise.replace(plain) {
                        old.retire(device);
                    }
                } else {
                    custom.push((i, plain));
                }
            }
            Ok(())
        })();
        let noise = match (made, noise) {
            (Ok(()), Some(noise)) => Ok(noise),
            (Ok(()), None) => {
                let side = pack.settings.noise_texture_resolution.clamp(1, 2048);
                let pixels = RgbaImage::from_raw(side, side, noise_texels(side))
                    .ok_or_else(|| anyhow::anyhow!("noise texels of the wrong size"))?;
                Plain::upload(device, pixels).map(|(plain, init)| {
                    inits.push(init);
                    plain
                })
            }
            (Err(e), noise) => {
                if let Some(noise) = noise {
                    noise.retire(device);
                }
                Err(e)
            }
        };
        match noise {
            Ok(noise) => Ok((Self { noise, custom }, inits)),
            Err(e) => {
                for (_, plain) in custom {
                    plain.retire(device);
                }
                Err(e)
            }
        }
    }

    /// The pack's texture for `sampler` where `reads` takes its stage.
    pub(super) fn custom(
        &self,
        pack: &CompiledPack,
        sampler: &str,
        reads: impl Fn(&CustomTexture) -> bool,
    ) -> Option<B::Texture> {
        self.custom.iter().find_map(|(i, plain)| {
            let texture = pack.textures.get(*i)?;
            (texture.sampler == sampler && reads(texture)).then_some(plain.texture)
        })
    }

    pub(super) fn retire(self, device: &B::Device) {
        self.noise.retire(device);
        for (_, plain) in self.custom {
            plain.retire(device);
        }
    }
}

/// `noisetex`: random colours, `side` square, the same every load.
fn noise_texels(side: u32) -> Vec<u8> {
    // xorshift32 from a fixed seed.
    let mut state = 0x9E37_79B9u32;
    (0..side * side * 4)
        .map(|i| {
            if i % 4 == 3 {
                return 255;
            }
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 24) as u8
        })
        .collect()
}

/// What samplers of resources not drawn read: white, a flat normal map
/// (`normals`), black (`specular`), and a depth of 1 (nothing in front:
/// shadow maps lit everywhere), cleared with the pack's first frame.
pub(crate) struct Placeholders<B: Backend> {
    pub white: Plain<B>,
    pub normal: Plain<B>,
    pub black: Plain<B>,
    pub depth: Depth<B>,
}

impl<B: Backend> Placeholders<B> {
    /// The placeholders, and their pixels for the next frame to copy in.
    pub(super) fn new(
        device: &B::Device,
        depth_format: Format,
    ) -> anyhow::Result<(Self, Vec<PendingInit<B>>)> {
        let mut made: Vec<Plain<B>> = Vec::new();
        let mut inits = Vec::new();
        for texel in [[255; 4], [128, 128, 255, 255], [0, 0, 0, 0]] {
            match Plain::upload(device, RgbaImage::from_pixel(1, 1, image::Rgba(texel))) {
                Ok((plain, init)) => {
                    made.push(plain);
                    inits.push(init);
                }
                Err(e) => {
                    for plain in made {
                        plain.retire(device);
                    }
                    return Err(e);
                }
            }
        }
        let depth = match Depth::new(device, depth_format, Extent::new(1, 1)) {
            Ok(depth) => depth,
            Err(e) => {
                for plain in made {
                    plain.retire(device);
                }
                return Err(e);
            }
        };
        let mut made = made.into_iter();
        let (Some(white), Some(normal), Some(black)) = (made.next(), made.next(), made.next())
        else {
            unreachable!("three made");
        };
        Ok((
            Self {
                white,
                normal,
                black,
                depth,
            },
            inits,
        ))
    }

    pub(super) fn retire(self, device: &B::Device) {
        self.white.retire(device);
        self.normal.retire(device);
        self.black.retire(device);
        self.depth.retire(device);
    }
}
