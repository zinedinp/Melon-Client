//! The GUI uniform blocks on Vulkan: each frame slot's blocks in a mapped
//! ring, and a set per slot naming them and the item glint. What the blocks
//! hold is [`gui_blocks`](crate::gfx::gui_blocks)'.

use ash::vk;
use image::RgbaImage;
use majestix_vk::{
    Binding, Descriptor, DescriptorSet, DescriptorSetLayout, Frames, Image, ImageDesc, ImageView,
    Mapped, MemoryUse, Queue, Sampler, Slot, ViewDesc, Write,
};
use miraculix::cast::Cast;

use crate::gfx::gui_blocks::{
    BLOCKS, DynamicTransforms, GLINT_BINDING, Globals, GuiFrame, IDENTITY, STRIDE, glint_millis,
    projection,
};

/// The blocks' stages.
const BLOCK_STAGES: vk::ShaderStageFlags = vk::ShaderStageFlags::from_raw(
    vk::ShaderStageFlags::VERTEX.as_raw() | vk::ShaderStageFlags::FRAGMENT.as_raw(),
);

/// The set's bindings: the blocks, then the glint.
pub const BINDINGS: [Binding; 4] = [
    block_binding(0),
    block_binding(1),
    block_binding(2),
    Binding {
        binding: GLINT_BINDING,
        ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER,
        count: 1,
        stages: vk::ShaderStageFlags::FRAGMENT,
    },
];
const _: () = assert!(BLOCKS.len() == 3);

const fn block_binding(binding: u32) -> Binding {
    Binding {
        binding,
        ty: vk::DescriptorType::UNIFORM_BUFFER,
        count: 1,
        stages: BLOCK_STAGES,
    }
}

/// Each frame slot's blocks in one ring, and a set per slot naming them and
/// the glint.
pub struct GuiUniforms {
    /// majestix-vk's part; given up in [`Self::destroy`], before the device goes.
    own: Option<Own>,
}

struct Own {
    device: majestix_vk::Device,
    layout: DescriptorSetLayout,
    ring: Mapped<u8>,
    /// The ring's slots, by index.
    slots: Vec<Slot>,
    /// Linear and repeating, as the glint scrolls.
    sampler: Sampler,
    /// The glint's own copy and its view.
    glint: (Image, ImageView),
    /// By slot index.
    sets: Vec<DescriptorSet>,
}

impl GuiUniforms {
    /// The blocks of every slot of `frames` in one ring, each slot with its
    /// set, `glint` uploaded on `queue` as the item glint.
    ///
    /// # Errors
    ///
    /// When the ring, the sets or the glint can't be made.
    pub fn new(
        layer: &majestix_vk::Device,
        queue: &Queue,
        frames: &Frames,
        glint: &RgbaImage,
    ) -> anyhow::Result<Self> {
        let layout = layer.create_descriptor_set_layout(&BINDINGS)?;
        let made = Mapped::<u8>::new(
            layer,
            frames,
            (STRIDE * BLOCKS.len() as u64).wrapping_as::<usize>(),
            vk::BufferUsageFlags::UNIFORM_BUFFER,
            MemoryUse::Upload,
        )
        .and_then(|ring| Ok((ring, layer.create_sampler(&sampler_info())?)));
        let (ring, sampler) = match made {
            Ok(made) => made,
            Err(e) => {
                layer.retire(layout);
                return Err(e.into());
            }
        };
        let slots: Vec<Slot> = frames.slots().collect();
        let made = upload(layer, queue, glint).and_then(|glint| {
            match sets(layer, layout, &ring, &slots, glint.1, sampler) {
                Ok(sets) => Ok((glint, sets)),
                Err(e) => {
                    retire_glint(layer, glint);
                    Err(e)
                }
            }
        });
        let (glint, sets) = match made {
            Ok(made) => made,
            Err(e) => {
                layer.retire(sampler);
                layer.retire(layout);
                return Err(e);
            }
        };
        Ok(Self {
            own: Some(Own {
                device: layer.clone(),
                layout,
                ring,
                slots,
                sampler,
                glint,
                sets,
            }),
        })
    }

    /// Set 1 of the GUI pipelines, majestix-vk's.
    #[must_use]
    pub fn set_layout(&self) -> DescriptorSetLayout {
        self.own().layout
    }

    /// Writes the frame's blocks.
    ///
    /// # Panics
    ///
    /// After [`Self::destroy`].
    pub fn write(&mut self, frame: &majestix_vk::Frame<'_>, gui: &GuiFrame) {
        let own = self
            .own
            .as_mut()
            .expect("gui uniforms written after destroy");
        let transforms = DynamicTransforms {
            model_view: IDENTITY,
            texture: IDENTITY,
            color_modulator: [1.0; 4],
            model_offset: [0.0, 0.0, 0.0, glint_millis()],
        };
        let globals = Globals::of(gui);
        let stride = STRIDE.wrapping_as::<usize>();
        own.ring.write(frame, 0, &transforms);
        own.ring
            .write(frame, stride, &projection(gui.gui_size.0, gui.gui_size.1));
        own.ring.write(frame, 2 * stride, &globals);
    }

    /// Uploads `glint` on `queue` as the item glint, in new sets; the old
    /// ones and the old glint are retired, so frames in flight keep theirs.
    ///
    /// # Errors
    ///
    /// When the glint can't be uploaded.
    ///
    /// # Panics
    ///
    /// After [`Self::destroy`].
    pub fn bind_glint(&mut self, queue: &Queue, glint: &RgbaImage) -> anyhow::Result<()> {
        let own = self.own.as_mut().expect("gui uniforms bound after destroy");
        let device = &own.device;
        let new = upload(device, queue, glint)?;
        let sets = match sets(
            device,
            own.layout,
            &own.ring,
            &own.slots,
            new.1,
            own.sampler,
        ) {
            Ok(sets) => sets,
            Err(e) => {
                retire_glint(device, new);
                return Err(e);
            }
        };
        for set in std::mem::replace(&mut own.sets, sets) {
            device.retire(set);
        }
        retire_glint(device, std::mem::replace(&mut own.glint, new));
        Ok(())
    }

    /// Frame slot `slot`'s set.
    #[must_use]
    pub fn set(&self, slot: usize) -> DescriptorSet {
        self.own().sets[slot]
    }

    /// Retires the ring, the sets, the glint, the sampler and the layout.
    pub fn destroy(&mut self) {
        if let Some(own) = self.own.take() {
            for set in own.sets {
                own.device.retire(set);
            }
            retire_glint(&own.device, own.glint);
            own.device.retire(own.sampler);
            own.device.retire(own.layout);
        }
    }

    fn own(&self) -> &Own {
        self.own.as_ref().expect("gui uniforms used after destroy")
    }
}

/// Linear and repeating, one level: what the glint is drawn with.
fn sampler_info() -> vk::SamplerCreateInfo<'static> {
    vk::SamplerCreateInfo::default()
        .mag_filter(vk::Filter::LINEAR)
        .min_filter(vk::Filter::LINEAR)
        .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
        .address_mode_u(vk::SamplerAddressMode::REPEAT)
        .address_mode_v(vk::SamplerAddressMode::REPEAT)
        .address_mode_w(vk::SamplerAddressMode::REPEAT)
        .max_lod(0.0)
}

/// `pixels` in an image of its own, ready to sample, and its view.
fn upload(
    device: &majestix_vk::Device,
    queue: &Queue,
    pixels: &RgbaImage,
) -> anyhow::Result<(Image, ImageView)> {
    let (width, height) = pixels.dimensions();
    let image = device.create_image(&ImageDesc::d2(
        vk::Format::R8G8B8A8_UNORM,
        width,
        height,
        vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
    ))?;
    let region = vk::BufferImageCopy::default()
        .image_subresource(vk::ImageSubresourceLayers {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            mip_level: 0,
            base_array_layer: 0,
            layer_count: 1,
        })
        .image_extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        });
    let view = device
        .upload_image(
            queue,
            image,
            pixels.as_raw(),
            &[region],
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
        )
        .and_then(|()| device.create_image_view(&ViewDesc::d2(image)));
    match view {
        Ok(view) => Ok((image, view)),
        Err(e) => {
            device.retire(image);
            Err(e.into())
        }
    }
}

/// A set per slot: its range of `ring` and the glint.
fn sets(
    device: &majestix_vk::Device,
    layout: DescriptorSetLayout,
    ring: &Mapped<u8>,
    slots: &[Slot],
    glint: ImageView,
    sampler: Sampler,
) -> anyhow::Result<Vec<DescriptorSet>> {
    let mut sets = Vec::with_capacity(slots.len());
    for &slot in slots {
        let start = ring.offset(slot);
        let block = |i: u32| {
            Write::new(
                i,
                Descriptor::Buffer {
                    buffer: ring.buffer(),
                    offset: start + u64::from(i) * STRIDE,
                    range: STRIDE,
                },
            )
        };
        let writes = [
            block(0),
            block(1),
            block(2),
            Write::new(
                GLINT_BINDING,
                Descriptor::Sampled {
                    view: glint,
                    sampler,
                    layout: vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                },
            ),
        ];
        match device.create_descriptor_set(layout, &writes) {
            Ok(set) => sets.push(set),
            Err(e) => {
                for set in sets {
                    device.retire(set);
                }
                return Err(e.into());
            }
        }
    }
    Ok(sets)
}

/// Retires a glint's view, then its image.
fn retire_glint(device: &majestix_vk::Device, (image, view): (Image, ImageView)) {
    device.retire(view);
    device.retire(image);
}
