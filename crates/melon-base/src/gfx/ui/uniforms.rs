//! The GUI uniform blocks: each frame slot's blocks in a mapped ring, and a
//! set per slot naming them and the item glint. What the blocks hold is
//! [`gui_blocks`](crate::gfx::gui_blocks)'.

use image::RgbaImage;
use majestix_core::backend::{Backend, Device, Frames, Mapped, Resource, Slot};
use majestix_core::desc::{
    AddressMode, BindingKind, BufferUsage, Filter, Format, LayoutEntry, SamplerDesc, TextureDesc,
    TextureUsage,
};
use miraculix::cast::Cast;
use numerobis::elem::as_bytes;

use crate::gfx::gui_blocks::{
    BLOCKS, DynamicTransforms, GLINT_BINDING, Globals, GuiFrame, IDENTITY, STRIDE, glint_millis,
    projection,
};
use crate::gfx::texture_update::PendingInit;

/// The set's bindings: the blocks, then the glint.
pub const LAYOUT: [LayoutEntry; 4] = [
    block_binding(0),
    block_binding(1),
    block_binding(2),
    LayoutEntry {
        binding: GLINT_BINDING,
        kind: BindingKind::SampledTexture,
    },
];
const _: () = assert!(BLOCKS.len() == 3);

const fn block_binding(binding: u32) -> LayoutEntry {
    LayoutEntry {
        binding,
        kind: BindingKind::Uniform,
    }
}

/// Each frame slot's blocks in one ring, and a set per slot naming them and
/// the glint.
pub struct GuiUniforms<B: Backend> {
    device: B::Device,
    ring: B::Mapped<u8>,
    /// Where each slot's blocks start in the ring's buffer.
    offsets: Vec<u64>,
    /// Linear and repeating, as the glint scrolls.
    sampler: B::Sampler,
    glint: B::Texture,
    /// By slot index.
    sets: Vec<B::BindSet>,
}

impl<B: Backend> GuiUniforms<B> {
    /// The blocks of every slot of `frames` in one ring, each slot with its
    /// set, and `glint` as the item glint, whose pixels the next frame is
    /// to copy in.
    ///
    /// # Errors
    ///
    /// When the ring, the sets or the glint can't be made.
    pub fn new(
        device: &B::Device,
        frames: &B::Frames,
        glint: &RgbaImage,
    ) -> anyhow::Result<(Self, PendingInit<B>)> {
        let bytes = (STRIDE * BLOCKS.len() as u64).wrapping_as::<usize>();
        let ring = device.create_mapped::<u8>(frames, bytes, BufferUsage::UNIFORM)?;
        let count = frames.count();
        let offsets: Vec<u64> = (0..count)
            .map(|index| ring.offset(Slot { index, count }))
            .collect();
        let sampler = device.create_sampler(&SamplerDesc {
            mag: Filter::Linear,
            min: Filter::Linear,
            address: [AddressMode::Repeat; 3],
            max_lod: 0.0,
            ..SamplerDesc::default()
        })?;
        let (texture, sets) = bind::<B>(device, ring.buffer(), &offsets, sampler, glint)
            .inspect_err(|_| device.retire_sampler(sampler))?;
        let made = Self {
            device: device.clone(),
            ring,
            offsets,
            sampler,
            glint: texture,
            sets,
        };
        Ok((made, init(texture, glint)))
    }

    /// Writes the frame's blocks.
    pub fn write(&mut self, frame: &B::Frame<'_>, gui: &GuiFrame) {
        let transforms = DynamicTransforms {
            model_view: IDENTITY,
            texture: IDENTITY,
            color_modulator: [1.0; 4],
            model_offset: [0.0, 0.0, 0.0, glint_millis()],
        };
        let globals = Globals::of(gui);
        let stride = STRIDE.wrapping_as::<usize>();
        let mut out = self.ring.write(frame);
        let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
        put(0, as_bytes(std::slice::from_ref(&transforms)));
        put(
            stride,
            as_bytes(&projection(gui.gui_size.0, gui.gui_size.1)),
        );
        put(2 * stride, as_bytes(std::slice::from_ref(&globals)));
    }

    /// Binds `glint` as the item glint, in new sets; the old ones and the
    /// old glint are retired, so frames in flight keep theirs. The next
    /// frame is to copy its pixels in.
    ///
    /// # Errors
    ///
    /// When the glint or its sets can't be made; the old one stays then.
    pub fn bind_glint(&mut self, glint: &RgbaImage) -> anyhow::Result<PendingInit<B>> {
        let (texture, sets) = bind::<B>(
            &self.device,
            self.ring.buffer(),
            &self.offsets,
            self.sampler,
            glint,
        )?;
        for set in std::mem::replace(&mut self.sets, sets) {
            self.device.retire_bind_set(set);
        }
        self.device
            .retire_texture(std::mem::replace(&mut self.glint, texture));
        Ok(init(texture, glint))
    }

    /// Frame slot `slot`'s set.
    #[must_use]
    pub fn set(&self, slot: usize) -> &B::BindSet {
        &self.sets[slot]
    }
}

impl<B: Backend> Drop for GuiUniforms<B> {
    fn drop(&mut self) {
        for set in self.sets.drain(..) {
            self.device.retire_bind_set(set);
        }
        self.device.retire_texture(self.glint);
        self.device.retire_sampler(self.sampler);
    }
}

/// `pixels` as `texture`'s first contents.
fn init<B: Backend>(texture: B::Texture, pixels: &RgbaImage) -> PendingInit<B> {
    PendingInit {
        texture,
        parts: vec![(0, 0, pixels.clone())],
    }
}

/// A texture of `glint`'s size, and a set per slot: its range of `ring`
/// and the texture.
fn bind<B: Backend>(
    device: &B::Device,
    ring: B::Buffer,
    offsets: &[u64],
    sampler: B::Sampler,
    glint: &RgbaImage,
) -> anyhow::Result<(B::Texture, Vec<B::BindSet>)> {
    let texture = device.create_texture(&TextureDesc::d2(
        Format::Rgba8Unorm,
        glint.width(),
        glint.height(),
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    ))?;
    let mut sets = Vec::with_capacity(offsets.len());
    for &start in offsets {
        let block = |i: u32| Resource::Uniform {
            buffer: ring,
            offset: start + u64::from(i) * STRIDE,
            size: STRIDE,
        };
        let made = device.create_bind_set(
            &LAYOUT,
            &[
                (0, block(0)),
                (1, block(1)),
                (2, block(2)),
                (GLINT_BINDING, Resource::Sampled { texture, sampler }),
            ],
        );
        match made {
            Ok(set) => sets.push(set),
            Err(e) => {
                for set in sets {
                    device.retire_bind_set(set);
                }
                device.retire_texture(texture);
                return Err(e.into());
            }
        }
    }
    Ok((texture, sets))
}
