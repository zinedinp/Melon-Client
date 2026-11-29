//! Texture uploads recorded into the frame's command buffer: the first
//! contents of new textures and rewrites of parts of existing ones
//! (animated atlas sprites, icon pages). Nothing waits for the GPU; the
//! staging buffer is the frame slot's own.

use ash::vk;
use image::RgbaImage;
use majestix_vk::{Barriers, Frame, Image, ImageBarrier, Queue, Recording, Scope, Staging};

/// Where textures are sampled: pack GUI shaders read them in `.vsh` too.
const SAMPLED: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw(),
    ),
    vk::AccessFlags2::SHADER_READ,
);
const WRITE: Scope = Scope::new(
    vk::PipelineStageFlags2::COPY,
    vk::AccessFlags2::TRANSFER_WRITE,
);
/// Staging offsets of texel copies: a multiple of the texel size.
const ALIGN: usize = 16;

/// A new texture's contents, copied in before anything samples it.
pub struct PendingInit {
    pub image: Image,
    pub mip_levels: u32,
    pub layer_count: u32,
    /// `(layer, level, pixels)`, each covering its whole level.
    pub parts: Vec<(u32, u32, RgbaImage)>,
}

impl PendingInit {
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.parts
            .iter()
            .map(|(_, _, image)| image.as_raw().len() as u64)
            .sum()
    }

    /// The regions of [`parts`](Self::parts), their pixels one after
    /// another from offset 0.
    fn regions(&self) -> Vec<vk::BufferImageCopy> {
        let mut offset = 0;
        self.parts
            .iter()
            .map(|(layer, level, image)| {
                let region = copy_region(offset, *level, *layer, (0, 0), image.dimensions());
                offset += image.as_raw().len() as u64;
                region
            })
            .collect()
    }
}

/// One queued region.
pub struct PendingUpdate {
    pub image: Image,
    /// The mip level, with `x`/`y` in its pixels.
    pub level: u32,
    pub x: u32,
    pub y: u32,
    pub pixels: RgbaImage,
}

fn copy_region(
    offset: u64,
    level: u32,
    layer: u32,
    (x, y): (u32, u32),
    (width, height): (u32, u32),
) -> vk::BufferImageCopy {
    vk::BufferImageCopy::default()
        .buffer_offset(offset)
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: level,
            base_array_layer: layer,
            layer_count: 1,
        })
        .image_offset(vk::Offset3D {
            x: i32::try_from(x).unwrap_or(i32::MAX),
            y: i32::try_from(y).unwrap_or(i32::MAX),
            z: 0,
        })
        .image_extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        })
}

/// Staging bytes `inits` and `updates` need, aligned copies included.
fn total(inits: &[PendingInit], updates: &[PendingUpdate]) -> usize {
    let parts = inits
        .iter()
        .flat_map(|i| &i.parts)
        .map(|(_, _, image)| image.as_raw().len());
    let updates = updates.iter().map(|u| u.pixels.as_raw().len());
    parts
        .chain(updates)
        .map(|n| n.next_multiple_of(ALIGN))
        .sum()
}

/// Room in `staging` for `inits` and `updates`, before the frame acquires
/// an image.
///
/// # Errors
///
/// Out of memory.
pub fn prepare(
    staging: &mut Staging,
    frame: &Frame<'_>,
    inits: &[PendingInit],
    updates: &[PendingUpdate],
) -> anyhow::Result<()> {
    Ok(staging.prepare(frame, total(inits, updates))?)
}

/// Copies `inits`, then `updates`, into `staging` and records their
/// uploads, ahead of the frame's draws. Textures retired since they were
/// queued are left out.
pub fn record(
    device: &majestix_vk::Device,
    staging: &mut Staging,
    frame: &Frame<'_>,
    rec: &mut Recording<'_>,
    inits: &[PendingInit],
    updates: &[PendingUpdate],
) {
    let inits: Vec<&PendingInit> = inits.iter().filter(|i| device.is_live(&i.image)).collect();
    let updates: Vec<&PendingUpdate> = updates
        .iter()
        .filter(|u| device.is_live(&u.image))
        .collect();
    record_inits(staging, frame, rec, &inits);
    record_updates(staging, frame, rec, &updates);
}

/// Uploads `inits` at once, waiting for just that submit: a burst too big
/// for the frame's staging buffer (the block atlas while loading), and the
/// post chains' inputs.
///
/// # Errors
///
/// Out of memory, or the device is lost.
pub fn submit_now(
    device: &majestix_vk::Device,
    queue: &Queue,
    inits: &[PendingInit],
) -> anyhow::Result<()> {
    let regions: Vec<_> = inits.iter().map(PendingInit::regions).collect();
    let bytes: Vec<Vec<u8>> = inits
        .iter()
        .map(|i| {
            i.parts
                .iter()
                .flat_map(|(_, _, p)| p.as_raw())
                .copied()
                .collect()
        })
        .collect();
    let uploads: Vec<_> = inits
        .iter()
        .zip(&bytes)
        .zip(&regions)
        .filter(|((i, _), _)| device.is_live(&i.image))
        .map(|((i, b), r)| (i.image, b.as_slice(), r.as_slice()))
        .collect();
    Ok(device.upload_images(queue, &uploads, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)?)
}

fn record_inits(
    staging: &mut Staging,
    frame: &Frame<'_>,
    rec: &mut Recording<'_>,
    inits: &[&PendingInit],
) {
    if inits.is_empty() {
        return;
    }
    let barriers = |src, dst, old, new| -> Vec<ImageBarrier> {
        inits
            .iter()
            .map(|init| ImageBarrier::whole(init.image, src, dst, old, new))
            .collect()
    };
    rec.barrier(&Barriers {
        images: &barriers(
            Scope::NONE,
            WRITE,
            vk::ImageLayout::UNDEFINED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        ),
        ..Barriers::default()
    });
    for init in inits {
        let mut src = None;
        let regions: Vec<vk::BufferImageCopy> = init
            .parts
            .iter()
            .filter_map(|(layer, level, image)| {
                let (buffer, offset) = staging.push(frame, image.as_raw(), ALIGN)?;
                src = Some(buffer);
                Some(copy_region(
                    offset,
                    *level,
                    *layer,
                    (0, 0),
                    image.dimensions(),
                ))
            })
            .collect();
        if let Some(src) = src {
            rec.copy_buffer_to_image(
                src,
                init.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &regions,
            );
        }
    }
    rec.barrier(&Barriers {
        images: &barriers(
            WRITE,
            SAMPLED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        ),
        ..Barriers::default()
    });
}

fn record_updates(
    staging: &mut Staging,
    frame: &Frame<'_>,
    rec: &mut Recording<'_>,
    updates: &[&PendingUpdate],
) {
    if updates.is_empty() {
        return;
    }
    let mut images: Vec<Image> = Vec::new();
    for update in updates {
        if !images.contains(&update.image) {
            images.push(update.image);
        }
    }
    let barriers = |src, dst, old, new| -> Vec<ImageBarrier> {
        images
            .iter()
            .map(|&image| ImageBarrier::whole(image, src, dst, old, new))
            .collect()
    };
    rec.barrier(&Barriers {
        images: &barriers(
            SAMPLED,
            WRITE,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        ),
        ..Barriers::default()
    });
    let mut regions: Vec<Vec<vk::BufferImageCopy>> = vec![Vec::new(); images.len()];
    let mut src = None;
    for update in updates {
        let Some((buffer, offset)) = staging.push(frame, update.pixels.as_raw(), ALIGN) else {
            continue;
        };
        src = Some(buffer);
        let image = images
            .iter()
            .position(|&i| i == update.image)
            .expect("collected above");
        regions[image].push(copy_region(
            offset,
            update.level,
            0,
            (update.x, update.y),
            update.pixels.dimensions(),
        ));
    }
    if let Some(src) = src {
        for (&image, regions) in images.iter().zip(&regions) {
            if !regions.is_empty() {
                rec.copy_buffer_to_image(
                    src,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    regions,
                );
            }
        }
    }
    rec.barrier(&Barriers {
        images: &barriers(
            WRITE,
            SAMPLED,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        ),
        ..Barriers::default()
    });
}
