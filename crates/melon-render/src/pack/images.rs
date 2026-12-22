//! A pack's own images (custom images, `image.<name>` in
//! `shaders.properties`): written as storage (`image3D voxel_img`) and
//! sampled by their sampler's name (`sampler3D voxelSampler`), often in
//! one dispatch. Made with the screen; between uses each rests in
//! [`REST`], kept in one layout ([`TextureUsage::GENERAL`]).

use majestix_core::backend::{Backend, Barrier, Device as _, Recording as _, Resource};
use majestix_core::desc::{Access, ClearValue, Dimension, Extent, TextureDesc, TextureUsage};
use melon_shaderpack::ir::{CompiledPack, CustomImage, ImageSize};
use miraculix::cast::Cast;

use super::Samplers;
use super::format::{self, Numeric};

/// How the images rest between uses: read and written in shaders.
pub(crate) const REST: Access = Access::STORAGE_READ
    .with(Access::STORAGE_WRITE)
    .with(Access::SAMPLED_READ);

/// One image: its texture and what its texels are.
struct Image<B: Backend> {
    texture: B::Texture,
    numeric: Numeric,
}

/// The pack's images, by [`CompiledPack::images`]' order.
pub(crate) struct PackImages<B: Backend> {
    images: Vec<Image<B>>,
}

impl<B: Backend> Default for PackImages<B> {
    fn default() -> Self {
        Self { images: Vec::new() }
    }
}

/// `image`'s extent and dimension on a screen of `screen`.
fn shape(image: &CustomImage, screen: Extent) -> (Extent, Dimension) {
    match image.size {
        ImageSize::Fixed {
            width,
            height,
            depth: Some(depth),
        } => (
            Extent {
                width,
                height,
                depth,
            },
            Dimension::D3,
        ),
        ImageSize::Fixed { width, height, .. } => (Extent::new(width, height), Dimension::D2),
        ImageSize::Screen([x, y]) => {
            let side = |screen: u32, share: f32| {
                (screen.nearest_as::<f32>() * share)
                    .round()
                    .saturating_as::<u32>()
                    .max(1)
            };
            (
                Extent::new(side(screen.width, x), side(screen.height, y)),
                Dimension::D2,
            )
        }
    }
}

impl<B: Backend> PackImages<B> {
    /// `pack`'s images for a screen of `screen`, in their exact formats
    /// (the shaders name them).
    pub(super) fn new(
        device: &B::Device,
        pack: &CompiledPack,
        screen: Extent,
    ) -> anyhow::Result<Self> {
        let mut made = Self::default();
        for image in &pack.images {
            match Self::make(device, image, screen) {
                Ok(i) => made.images.push(i),
                Err(e) => {
                    made.retire(device);
                    return Err(e.context(format!("image {}", image.name)));
                }
            }
        }
        Ok(made)
    }

    fn make(device: &B::Device, image: &CustomImage, screen: Extent) -> anyhow::Result<Image<B>> {
        let usage = TextureUsage::STORAGE
            | TextureUsage::SAMPLED
            | TextureUsage::GENERAL
            | TextureUsage::COPY_DST;
        let (wanted, numeric) = format::pick(&image.format, |_| true)?;
        anyhow::ensure!(
            device.supports(wanted, usage),
            "the device can't store {} images",
            image.format
        );
        let (extent, dimension) = shape(image, screen);
        let texture = device.create_texture(&TextureDesc {
            extent,
            dimension,
            ..TextureDesc::d2(wanted, extent.width, extent.height, usage)
        })?;
        Ok(Image { texture, numeric })
    }

    /// What binds image or sampler `name` of GLSL type `ty`, if it is one
    /// of the pack's images.
    pub(super) fn resource(
        &self,
        pack: &CompiledPack,
        (name, ty): (&str, &str),
        samplers: &Samplers<B>,
    ) -> Option<anyhow::Result<Resource<B>>> {
        let (at, info) = pack
            .images
            .iter()
            .enumerate()
            .find(|(_, i)| i.name == name || i.sampler.as_deref() == Some(name))?;
        let image = self.images.get(at)?;
        let integer = ["usampler", "isampler", "uimage", "iimage"]
            .iter()
            .any(|p| ty.starts_with(p));
        let three = ty.ends_with("3D");
        let checked = (|| {
            anyhow::ensure!(
                three == info.is_3d(),
                "{name} is read as {ty}, its image isn't"
            );
            anyhow::ensure!(
                integer == image.numeric.integer(),
                "{name} is read as {ty}, its image is {}",
                info.format
            );
            Ok(if info.name == name {
                Resource::Image {
                    texture: image.texture,
                    mip: 0,
                }
            } else {
                // Iris's: integer images unfiltered, the others linear.
                let sampler = if integer {
                    samplers.nearest
                } else {
                    samplers.linear
                };
                Resource::Sampled {
                    texture: image.texture,
                    sampler,
                }
            })
        })();
        Some(checked)
    }

    /// Every image to zero, from nothing defined.
    pub(super) fn init(&self, rec: &mut B::Recording<'_>) {
        self.clear(rec, |_| true, Access::NONE);
    }

    /// The images `pack` clears each frame (`clear` true) to zero.
    pub(super) fn begin_frame(&self, rec: &mut B::Recording<'_>, pack: &CompiledPack) {
        self.clear(rec, |at| pack.images.get(at).is_some_and(|i| i.clear), REST);
        self.settle(rec);
    }

    fn clear(&self, rec: &mut B::Recording<'_>, which: impl Fn(usize) -> bool, from: Access) {
        let cleared: Vec<B::Texture> = self
            .images
            .iter()
            .enumerate()
            .filter(|(at, _)| which(*at))
            .map(|(_, i)| i.texture)
            .collect();
        if cleared.is_empty() {
            return;
        }
        let to: Vec<Barrier<B>> = cleared
            .iter()
            .map(|&t| Barrier::discard(t, from, Access::COPY_WRITE))
            .collect();
        rec.barrier(&to);
        for &texture in &cleared {
            rec.clear_texture(texture, ClearValue::Color([0.0; 4]));
        }
        let back: Vec<Barrier<B>> = cleared
            .iter()
            .map(|&t| Barrier::texture(t, Access::COPY_WRITE, REST))
            .collect();
        rec.barrier(&back);
    }

    /// What the shaders wrote, seen by what runs next.
    pub(super) fn settle(&self, rec: &mut B::Recording<'_>) {
        if self.images.is_empty() {
            return;
        }
        let all: Vec<Barrier<B>> = self
            .images
            .iter()
            .map(|i| Barrier::texture(i.texture, REST, REST))
            .collect();
        rec.barrier(&all);
    }

    pub(super) fn retire(self, device: &B::Device) {
        for image in self.images {
            device.retire_texture(image.texture);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_take_their_size_or_the_screens() {
        let image = |size| CustomImage {
            name: "voxel_img".to_owned(),
            sampler: Some("voxelSampler".to_owned()),
            format: "r8ui".to_owned(),
            clear: true,
            size,
        };
        let screen = Extent::new(1920, 1080);
        let fixed = image(ImageSize::Fixed {
            width: 192,
            height: 96,
            depth: Some(192),
        });
        assert_eq!(
            shape(&fixed, screen),
            (
                Extent {
                    width: 192,
                    height: 96,
                    depth: 192
                },
                Dimension::D3
            )
        );
        assert_eq!(
            shape(&image(ImageSize::Screen([0.5, 0.25])), screen),
            (Extent::new(960, 270), Dimension::D2)
        );
    }
}
