//! A pack's images: its colour buffers, two images each for the
//! ping-pong (`melon_shaderpack::optifine::flip`), the depth copies, the
//! image `final` draws into, and what stands in for what isn't drawn yet.

use ash::vk;
use majestix_vk::{Device, Image, ImageDesc, ImageView, Queue, ViewDesc};

use melon_shaderpack::ir::{CompiledPack, CustomTexture};

use super::format::Numeric;

/// One of a buffer's two images: the view passes sample (every mip) and
/// the one they draw into (the first).
pub(crate) struct Half {
    pub image: Image,
    pub sampled: ImageView,
    pub drawn: ImageView,
}

/// A colour buffer's format and what it needs.
#[derive(Clone, Copy)]
pub(crate) struct BufferFormat {
    pub format: vk::Format,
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
    Color(vk::ClearColorValue),
    /// The frame's fog colour, as vanilla clears the frame (`gcolor`).
    Fog,
}

pub(crate) struct Buffer {
    pub format: BufferFormat,
    pub halves: [Half; 2],
}

/// The mips of a `width` × `height` image down to 1 × 1.
pub(crate) fn mip_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

pub(crate) fn retire_half(device: &Device, half: &Half) {
    device.retire(half.drawn);
    if half.sampled != half.drawn {
        device.retire(half.sampled);
    }
    device.retire(half.image);
}

/// A colour image of `format` at `extent`, with every mip when `mipmapped`.
pub(crate) fn make_half(
    device: &Device,
    format: &BufferFormat,
    extent: vk::Extent2D,
) -> anyhow::Result<Half> {
    let mut desc = ImageDesc::d2(
        format.format,
        extent.width,
        extent.height,
        vk::ImageUsageFlags::COLOR_ATTACHMENT
            | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_DST
            | vk::ImageUsageFlags::TRANSFER_SRC,
    );
    if format.mipmapped {
        desc.mips = mip_count(extent.width, extent.height);
    }
    let image = device.create_image(&desc)?;
    let first = vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    };
    let drawn = match device.create_image_view(&ViewDesc {
        range: Some(first),
        ..ViewDesc::d2(image)
    }) {
        Ok(view) => view,
        Err(e) => {
            device.retire(image);
            return Err(e.into());
        }
    };
    let sampled = if desc.mips > 1 {
        match device.create_image_view(&ViewDesc::d2(image)) {
            Ok(view) => view,
            Err(e) => {
                device.retire(drawn);
                device.retire(image);
                return Err(e.into());
            }
        }
    } else {
        drawn
    };
    Ok(Half {
        image,
        sampled,
        drawn,
    })
}

impl Buffer {
    pub(crate) fn new(
        device: &Device,
        format: BufferFormat,
        extent: vk::Extent2D,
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

    pub(crate) fn retire(self, device: &Device) {
        for half in self.halves {
            retire_half(device, &half);
        }
    }
}

/// A depth image packs sample (`depthtex*`): its view of the depth alone,
/// and the whole image's, which passes draw into.
pub(crate) struct Depth {
    pub image: Image,
    pub view: ImageView,
    pub attach: ImageView,
}

impl Depth {
    pub(crate) fn new(
        device: &Device,
        format: vk::Format,
        extent: vk::Extent2D,
    ) -> anyhow::Result<Self> {
        let image = device.create_image(&ImageDesc::d2(
            format,
            extent.width,
            extent.height,
            vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST,
        ))?;
        let view = device.create_image_view(&ViewDesc {
            range: Some(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::DEPTH,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            }),
            ..ViewDesc::d2(image)
        });
        let view = match view {
            Ok(view) => view,
            Err(e) => {
                device.retire(image);
                return Err(e.into());
            }
        };
        match device.create_image_view(&ViewDesc::d2(image)) {
            Ok(attach) => Ok(Self {
                image,
                view,
                attach,
            }),
            Err(e) => {
                device.retire(view);
                device.retire(image);
                Err(e.into())
            }
        }
    }

    pub(crate) fn retire(self, device: &Device) {
        device.retire(self.attach);
        device.retire(self.view);
        device.retire(self.image);
    }
}

/// A colour image a pass draws into and the compose samples.
pub(crate) struct Plain {
    pub image: Image,
    pub view: ImageView,
}

impl Plain {
    pub(super) fn new(
        device: &Device,
        format: vk::Format,
        extent: vk::Extent2D,
        usage: vk::ImageUsageFlags,
    ) -> anyhow::Result<Self> {
        let image = device.create_image(&ImageDesc::d2(
            format,
            extent.width,
            extent.height,
            usage | vk::ImageUsageFlags::SAMPLED,
        ))?;
        match device.create_image_view(&ViewDesc::d2(image)) {
            Ok(view) => Ok(Self { image, view }),
            Err(e) => {
                device.retire(image);
                Err(e.into())
            }
        }
    }

    /// `pixels` (RGBA8, `width` × `height`, the first row first) uploaded
    /// on `queue`, ready to sample. The first row is row 0, as GL's loaders
    /// upload a PNG.
    pub(super) fn upload(
        device: &Device,
        queue: &Queue,
        (width, height): (u32, u32),
        pixels: &[u8],
    ) -> anyhow::Result<Self> {
        let made = Self::new(
            device,
            vk::Format::R8G8B8A8_UNORM,
            vk::Extent2D { width, height },
            vk::ImageUsageFlags::TRANSFER_DST,
        )?;
        let region = vk::BufferImageCopy::default()
            .image_subresource(crate::post::gpu::COLOR_LAYER)
            .image_extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            });
        match device.upload_image(
            queue,
            made.image,
            pixels,
            &[region],
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        ) {
            Ok(()) => Ok(made),
            Err(e) => {
                made.retire(device);
                Err(e.into())
            }
        }
    }

    pub(super) fn retire(self, device: &Device) {
        device.retire(self.view);
        device.retire(self.image);
    }
}

/// `noisetex` (the pack's `texture.noise`, else random colours) and the
/// other textures the pack brings, by their index in
/// [`CompiledPack::textures`].
pub(crate) struct PackTextures {
    pub noise: Plain,
    pub custom: Vec<(usize, Plain)>,
}

impl PackTextures {
    pub(super) fn new(device: &Device, queue: &Queue, pack: &CompiledPack) -> anyhow::Result<Self> {
        let mut noise = None;
        let mut custom: Vec<(usize, Plain)> = Vec::new();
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
                let plain = Plain::upload(device, queue, image.dimensions(), image.as_raw())?;
                if texture.stage.is_none() {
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
                Plain::upload(device, queue, (side, side), &noise_texels(side))
            }
            (Err(e), noise) => {
                if let Some(noise) = noise {
                    noise.retire(device);
                }
                Err(e)
            }
        };
        match noise {
            Ok(noise) => Ok(Self { noise, custom }),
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
    ) -> Option<ImageView> {
        self.custom.iter().find_map(|(i, plain)| {
            let texture = pack.textures.get(*i)?;
            (texture.sampler == sampler && reads(texture)).then_some(plain.view)
        })
    }

    pub(super) fn retire(self, device: &Device) {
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
/// shadow maps lit everywhere).
pub(crate) struct Placeholders {
    pub white: Plain,
    pub normal: Plain,
    pub black: Plain,
    pub depth: Depth,
}

impl Placeholders {
    pub(super) fn new(
        device: &Device,
        queue: &Queue,
        depth_format: vk::Format,
    ) -> anyhow::Result<Self> {
        let white = Plain::upload(device, queue, (1, 1), &[255; 4])?;
        let normal = match Plain::upload(device, queue, (1, 1), &[128, 128, 255, 255]) {
            Ok(n) => n,
            Err(e) => {
                white.retire(device);
                return Err(e);
            }
        };
        let black = match Plain::upload(device, queue, (1, 1), &[0, 0, 0, 0]) {
            Ok(b) => b,
            Err(e) => {
                white.retire(device);
                normal.retire(device);
                return Err(e);
            }
        };
        let depth = match Depth::new(
            device,
            depth_format,
            vk::Extent2D {
                width: 1,
                height: 1,
            },
        ) {
            Ok(depth) => depth,
            Err(e) => {
                white.retire(device);
                normal.retire(device);
                black.retire(device);
                return Err(e);
            }
        };
        Ok(Self {
            white,
            normal,
            black,
            depth,
        })
    }

    pub(super) fn retire(self, device: &Device) {
        self.white.retire(device);
        self.normal.retire(device);
        self.black.retire(device);
        self.depth.retire(device);
    }
}
