//! GPU textures: 2D (UI sprites, font pages) and cubemaps (panorama).

use ash::vk;
use image::RgbaImage;
use majestix_vk::{
    Descriptor, DescriptorSet, DescriptorSetLayout, Image, ImageDesc, ImageView, MemoryUse,
    Priority, Sampler, ViewDesc, Write,
};

use super::texture_update::PendingInit;

/// A sampled image, its view and the set that binds them (set 0).
#[derive(Clone, Copy)]
pub struct Texture {
    pub image: Image,
    pub view: ImageView,
    pub set: DescriptorSet,
    /// 1 plus the smaller levels below the full-size image.
    pub mip_levels: u32,
    /// The handles belong to another slot (a freed slot showing the white texture).
    pub shared: bool,
}

impl Texture {
    /// The set's raw handle, for the passes that still record raw.
    #[must_use]
    pub fn descriptor_set(&self) -> vk::DescriptorSet {
        self.set.raw()
    }

    /// Hands its handles to the retire queue, unless they are another
    /// slot's: destroyed once the frames that drew it are done.
    pub fn retire(&self, device: &majestix_vk::Device) {
        if !self.shared {
            device.retire(self.set);
            device.retire(self.view);
            device.retire(self.image);
        }
    }
}

/// What every texture upload needs, bundled so callers pass one value.
#[derive(Clone, Copy)]
pub struct Uploader<'a> {
    pub device: &'a majestix_vk::Device,
    /// The texture set's layout: one combined image sampler at binding 0.
    pub layout: DescriptorSetLayout,
    pub sampler: Sampler,
}

impl Uploader<'_> {
    /// A 2D texture of `rgba`, uploaded by the next frame.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub fn image_2d(&self, rgba: &RgbaImage) -> anyhow::Result<(Texture, PendingInit)> {
        self.upload(std::slice::from_ref(rgba), &[], vk::ImageViewType::TYPE_2D)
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
    ) -> anyhow::Result<(Texture, PendingInit)> {
        self.upload(std::slice::from_ref(rgba), mips, vk::ImageViewType::TYPE_2D)
    }

    /// Six equal-size faces in Vulkan cubemap order (+X, -X, +Y, -Y, +Z, -Z).
    ///
    /// # Errors
    ///
    /// Out of memory, or faces of different sizes.
    pub fn cubemap(&self, faces: &[RgbaImage; 6]) -> anyhow::Result<(Texture, PendingInit)> {
        self.upload(faces, &[], vk::ImageViewType::CUBE)
    }

    /// A device-local `R8G8B8A8_UNORM` image, its view and descriptor set,
    /// ready to bind; its pixels are the [`PendingInit`], to record before
    /// the first draw that samples it (nothing here waits for the GPU).
    fn upload(
        &self,
        layers: &[RgbaImage],
        mips: &[RgbaImage],
        view_type: vk::ImageViewType,
    ) -> anyhow::Result<(Texture, PendingInit)> {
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
        let layer_count = u32::try_from(layers.len())?;
        let mip_levels = 1 + u32::try_from(mips.len())?;
        let image = self.device.create_image(&ImageDesc {
            extent: vk::Extent3D {
                width,
                height,
                depth: 1,
            },
            mips: mip_levels,
            layers: layer_count,
            flags: if view_type == vk::ImageViewType::CUBE {
                vk::ImageCreateFlags::CUBE_COMPATIBLE
            } else {
                vk::ImageCreateFlags::empty()
            },
            memory: MemoryUse::Device,
            priority: Priority::Normal,
            ..ImageDesc::d2(
                vk::Format::R8G8B8A8_UNORM,
                width,
                height,
                vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
            )
        })?;
        // What was made goes again when a later step fails (the VRAM
        // taken by another program): retiring the image takes its view
        // and set's validity with it.
        let made = (|| -> anyhow::Result<Texture> {
            let view = self.device.create_image_view(&ViewDesc {
                ty: view_type,
                ..ViewDesc::d2(image)
            })?;
            let set = self.device.create_descriptor_set(
                self.layout,
                &[Write::new(0, Descriptor::sampled(view, self.sampler))],
            );
            match set {
                Ok(set) => Ok(Texture {
                    image,
                    view,
                    set,
                    mip_levels,
                    shared: false,
                }),
                Err(e) => {
                    self.device.retire(view);
                    Err(e.into())
                }
            }
        })();
        let texture = match made {
            Ok(texture) => texture,
            Err(e) => {
                self.device.retire(image);
                return Err(e);
            }
        };
        Ok((
            texture,
            PendingInit {
                image,
                mip_levels,
                layer_count,
                parts,
            },
        ))
    }
}

/// The texture set's layout: one combined image sampler at binding 0, read
/// by vertex and fragment shaders.
///
/// # Errors
///
/// Out of memory.
pub fn create_set_layout(device: &majestix_vk::Device) -> anyhow::Result<DescriptorSetLayout> {
    Ok(device.create_descriptor_set_layout(&[majestix_vk::Binding {
        binding: 0,
        ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
        count: 1,
        stages: vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT,
    }])?)
}
