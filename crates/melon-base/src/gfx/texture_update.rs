//! Texture uploads recorded into the frame's command buffer: the first
//! contents of new textures and rewrites of parts of existing ones
//! (animated atlas sprites, icon pages). Nothing waits for the GPU; the
//! staging buffer is the frame slot's own.

use image::RgbaImage;
use majestix_core::backend::{Backend, Barrier, Device, Recording, Staging};
use majestix_core::desc::{Access, Extent, Region};
use majestix_core::image::Sink;

/// Staging offsets of texel copies: a multiple of the texel size.
const ALIGN: usize = 16;

/// A new texture's contents, copied in before anything samples it.
pub struct PendingInit<B: Backend> {
    pub texture: B::Texture,
    /// `(layer, level, pixels)`, each covering its whole level.
    pub parts: Vec<(u32, u32, RgbaImage)>,
}

impl<B: Backend> PendingInit<B> {
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.parts
            .iter()
            .map(|(_, _, image)| image.as_raw().len() as u64)
            .sum()
    }
}

/// One queued region.
pub struct PendingUpdate<B: Backend> {
    pub texture: B::Texture,
    /// The mip level, with `x`/`y` in its pixels.
    pub level: u32,
    pub x: u32,
    pub y: u32,
    pub pixels: RgbaImage,
}

/// Uploads `inits` at once in a submission of its own, ahead of the frame:
/// a burst too big for its staging buffer (the block atlas while loading).
///
/// # Errors
///
/// Out of memory, or the device is lost.
pub fn submit_now<B: Backend>(device: &B::Device, inits: &[PendingInit<B>]) -> anyhow::Result<()> {
    let inits: Vec<_> = inits
        .iter()
        .filter(|i| device.is_live_texture(i.texture))
        .collect();
    let parts = || inits.iter().flat_map(|i| &i.parts);
    let len: usize = parts()
        .map(|(_, _, image)| image.as_raw().len().next_multiple_of(ALIGN))
        .sum();
    if len == 0 {
        return Ok(());
    }
    let fill = |sink: &mut Sink<'_>| -> Result<(), B::Error> {
        let mut at = 0;
        for (_, _, image) in parts() {
            sink.put(at, image.as_raw());
            at += image.as_raw().len().next_multiple_of(ALIGN);
        }
        Ok(())
    };
    device.upload_with(&[], len as u64, ALIGN as u64, fill, |rec, src, start| {
        let textures = || inits.iter().map(|init| init.texture);
        barrier::<B>(rec, textures(), Access::NONE, Access::COPY_WRITE);
        let mut offset = start;
        for init in &inits {
            let regions: Vec<(u64, Region)> = init
                .parts
                .iter()
                .map(|(layer, level, image)| {
                    let at = offset;
                    offset += image.as_raw().len().next_multiple_of(ALIGN) as u64;
                    (at, region(*level, *layer, (0, 0), image.dimensions()))
                })
                .collect();
            rec.copy_buffer_to_texture_regions(src, init.texture, &regions);
        }
        barrier::<B>(rec, textures(), Access::COPY_WRITE, Access::SAMPLED_READ);
        Ok(())
    })?;
    Ok(())
}

fn region(level: u32, layer: u32, (x, y): (u32, u32), (width, height): (u32, u32)) -> Region {
    Region {
        mip: level,
        layer,
        x,
        y,
        z: 0,
        extent: Extent::new(width, height),
    }
}

/// Staging bytes `inits` and `updates` need, aligned copies included.
fn total<B: Backend>(inits: &[PendingInit<B>], updates: &[PendingUpdate<B>]) -> usize {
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
pub fn prepare<B: Backend>(
    staging: &mut B::Staging,
    frame: &B::Frame<'_>,
    inits: &[PendingInit<B>],
    updates: &[PendingUpdate<B>],
) -> anyhow::Result<()> {
    Ok(staging.prepare(frame, total(inits, updates))?)
}

/// Copies `inits`, then `updates`, into `staging` and records their
/// uploads, ahead of the frame's draws. Textures retired since they were
/// queued are left out.
pub fn record<B: Backend>(
    device: &B::Device,
    staging: &mut B::Staging,
    frame: &B::Frame<'_>,
    rec: &mut B::Recording<'_>,
    inits: &[PendingInit<B>],
    updates: &[PendingUpdate<B>],
) {
    let inits: Vec<_> = inits
        .iter()
        .filter(|i| device.is_live_texture(i.texture))
        .collect();
    let updates: Vec<_> = updates
        .iter()
        .filter(|u| device.is_live_texture(u.texture))
        .collect();
    record_inits::<B>(staging, frame, rec, &inits);
    record_updates::<B>(staging, frame, rec, &updates);
}

/// Every texture of `textures` from `before` to `after`.
fn barrier<B: Backend>(
    rec: &mut B::Recording<'_>,
    textures: impl Iterator<Item = B::Texture>,
    before: Access,
    after: Access,
) {
    let barriers: Vec<Barrier<B>> = textures
        .map(|texture| Barrier::texture(texture, before, after))
        .collect();
    rec.barrier(&barriers);
}

fn record_inits<B: Backend>(
    staging: &mut B::Staging,
    frame: &B::Frame<'_>,
    rec: &mut B::Recording<'_>,
    inits: &[&PendingInit<B>],
) {
    if inits.is_empty() {
        return;
    }
    let textures = || inits.iter().map(|init| init.texture);
    barrier::<B>(rec, textures(), Access::NONE, Access::COPY_WRITE);
    for init in inits {
        let mut src = None;
        let regions: Vec<(u64, Region)> = init
            .parts
            .iter()
            .filter_map(|(layer, level, image)| {
                let (buffer, offset) = staging.push(frame, image.as_raw(), ALIGN)?;
                src = Some(buffer);
                Some((offset, region(*level, *layer, (0, 0), image.dimensions())))
            })
            .collect();
        if let Some(src) = src {
            rec.copy_buffer_to_texture_regions(src, init.texture, &regions);
        }
    }
    barrier::<B>(rec, textures(), Access::COPY_WRITE, Access::SAMPLED_READ);
}

/// What is copied into one texture: staging offsets and regions.
type Copies<B> = (<B as Backend>::Texture, Vec<(u64, Region)>);

fn record_updates<B: Backend>(
    staging: &mut B::Staging,
    frame: &B::Frame<'_>,
    rec: &mut B::Recording<'_>,
    updates: &[&PendingUpdate<B>],
) {
    if updates.is_empty() {
        return;
    }
    let mut textures: Vec<Copies<B>> = Vec::new();
    let mut src = None;
    for update in updates {
        let at = textures
            .iter()
            .position(|(t, _)| *t == update.texture)
            .unwrap_or_else(|| {
                textures.push((update.texture, Vec::new()));
                textures.len() - 1
            });
        let Some((buffer, offset)) = staging.push(frame, update.pixels.as_raw(), ALIGN) else {
            continue;
        };
        src = Some(buffer);
        textures[at].1.push((
            offset,
            region(
                update.level,
                0,
                (update.x, update.y),
                update.pixels.dimensions(),
            ),
        ));
    }
    let all = || textures.iter().map(|&(texture, _)| texture);
    barrier::<B>(rec, all(), Access::SAMPLED_READ, Access::COPY_WRITE);
    if let Some(src) = src {
        for (texture, regions) in &textures {
            rec.copy_buffer_to_texture_regions(src, *texture, regions);
        }
    }
    barrier::<B>(rec, all(), Access::COPY_WRITE, Access::SAMPLED_READ);
}
