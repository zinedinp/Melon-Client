//! Two-phase occlusion culling of the terrain's multi-draws.
//!
//! Phase 1 draws the sections that were visible last frame. Then a depth
//! pyramid (Hi-Z) is built from what phase 1 left in the depth buffer, and
//! `shaders/occlusion.comp` tests every draw's section box against it.
//! Phase 2 draws the ones phase 1 left out that may be visible, and each
//! section's result is kept for the next frame. Only sections the pyramid
//! proves hidden are skipped, so the picture is the same as drawing all.
//! `shaders/compact.comp` packs each phase's draws, keeping each run's
//! order, and `vkCmdDrawIndexedIndirectCount` draws just those.
//! Off unless `MELON_OCCLUSION=1`: so far its overhead (a render pass split
//! and every draw issued twice) costs more than it saves in open terrain.

use ash::vk;
use majestix_vk::{
    Barriers, Binding, Buffer, BufferDesc, Descriptor, DescriptorSet, DescriptorSetLayout, Image,
    ImageBarrier, ImageDesc, ImageView, MemoryBarrier, MemoryUse, Pipeline, PipelineLayout,
    Recording, Sampler, Scope, Shader, Spirv, ViewDesc, Write,
};

use crate::vk_util::create_sampler;
use miraculix::cast::Cast;

const HIZ_SPV: Spirv = melon_base::built_shader!("hiz.comp");
const SELECT_SPV: Spirv = melon_base::built_shader!("occlusion_select.comp");
const CULL_SPV: Spirv = melon_base::built_shader!("occlusion.comp");
const COMPACT_SPV: Spirv = melon_base::built_shader!("compact.comp");

/// `occlusion.comp`'s threads per group.
const DRAWS_PER_GROUP: u32 = 64;
/// `hiz.comp`'s threads per group side.
const HIZ_GROUP: u32 = 8;
/// Pyramid levels at most: down to one texel for screens up to 32768 pixels wide.
const MAX_LEVELS: u32 = 15;
/// Sections the visibility buffer has room for at first (1 MiB).
const MIN_SLOTS: u32 = 1 << 18;
/// Bytes of `hiz.comp`'s push constants: two `ivec2`.
const HIZ_PUSH_SIZE: u32 = 16;
/// Bytes of `occlusion.comp`'s: a `mat4`, a `vec2` and two `uint`.
const CULL_PUSH_SIZE: u32 = 80;

/// Whether `MELON_OCCLUSION=1` turns the culling on.
pub(crate) fn wanted() -> bool {
    std::env::var_os("MELON_OCCLUSION").is_some_and(|v| v == "1")
}

/// Each section's visibility from the last frame that tested it, by slot.
struct Visible {
    buffer: Buffer,
    slots: u32,
    /// Whether it was zeroed since it was made.
    cleared: bool,
}

/// The depth pyramid, the views it is built through and the sets that
/// build it, sized with the screen.
struct Pyramid {
    image: Image,
    /// One per level, for `hiz.comp` to read and write.
    levels: Vec<ImageView>,
    /// Every level, for `occlusion.comp`.
    whole: ImageView,
    /// The depth buffer's depth aspect, which level 0 is built from.
    depth: ImageView,
    depth_image: Image,
    /// One per level: the level before it (the depth for level 0) into it.
    reduce_sets: Vec<DescriptorSet>,
    screen: vk::Extent2D,
}

impl Pyramid {
    /// Level `level`'s size, as Vulkan sizes the mip levels.
    fn size(&self, level: u32) -> vk::Extent2D {
        let base = base_size(self.screen);
        vk::Extent2D {
            width: (base.width >> level).max(1),
            height: (base.height >> level).max(1),
        }
    }
}

/// Level 0's size: half the screen's, rounded down.
fn base_size(screen: vk::Extent2D) -> vk::Extent2D {
    vk::Extent2D {
        width: (screen.width / 2).max(1),
        height: (screen.height / 2).max(1),
    }
}

/// Levels from level 0 down to one texel, at most [`MAX_LEVELS`].
fn level_count(screen: vk::Extent2D) -> u32 {
    let base = base_size(screen);
    let side = base.width.max(base.height);
    side.bit_width().min(MAX_LEVELS)
}

/// What a frame slot's cull set names: the draw buffers with the
/// visibility buffer, and the pyramid.
type CullKey = ([Buffer; 6], ImageView);

pub(crate) struct Occlusion {
    device: majestix_vk::Device,
    reduce_layout: DescriptorSetLayout,
    cull_layout: DescriptorSetLayout,
    reduce_pipeline_layout: PipelineLayout,
    cull_pipeline_layout: PipelineLayout,
    hiz: Pipeline,
    select: Pipeline,
    cull: Pipeline,
    compact: Pipeline,
    sampler: Sampler,
    /// One per frame in flight, made again when what it names changes.
    cull_sets: Vec<Option<(DescriptorSet, CullKey)>>,
    visible: Visible,
    pyramid: Option<Pyramid>,
}

/// A set layout of `types` at bindings 0, 1, …, for the compute stage.
fn set_layout(
    device: &majestix_vk::Device,
    types: &[vk::DescriptorType],
) -> anyhow::Result<DescriptorSetLayout> {
    let bindings: Vec<Binding> = (0..)
        .zip(types)
        .map(|(binding, &ty)| Binding {
            binding,
            ty,
            count: 1,
            stages: vk::ShaderStageFlags::COMPUTE,
        })
        .collect();
    Ok(device.create_descriptor_set_layout(&bindings)?)
}

/// A layout of `set` and `push_size` bytes of compute push constants.
fn pipeline_layout(
    device: &majestix_vk::Device,
    set: DescriptorSetLayout,
    push_size: u32,
) -> anyhow::Result<PipelineLayout> {
    Ok(device.create_pipeline_layout(
        &[set],
        &[vk::PushConstantRange {
            stage_flags: vk::ShaderStageFlags::COMPUTE,
            offset: 0,
            size: push_size,
        }],
    )?)
}

/// The compute pipeline of the build script's `spirv`, through the device's cache.
fn compute_pipeline(
    device: &majestix_vk::Device,
    layout: PipelineLayout,
    spirv: &Spirv,
) -> anyhow::Result<Pipeline> {
    let module = device.create_shader(spirv)?;
    let cache = melon_base::gfx::vulkan::pipeline::cache::of(device);
    let pipeline = device.create_compute_pipeline(layout, Shader::main(module), cache);
    device.retire(module);
    Ok(pipeline?)
}

/// Room for `slots` sections' visibility, in VRAM.
fn create_visible(device: &majestix_vk::Device, slots: u32) -> anyhow::Result<Visible> {
    let buffer = device.create_buffer(&BufferDesc::new(
        u64::from(slots) * 4,
        vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_DST,
        MemoryUse::Device,
    ))?;
    Ok(Visible {
        buffer,
        slots,
        cleared: false,
    })
}

/// The compute shaders' `access`.
fn compute(access: vk::AccessFlags2) -> Scope {
    Scope::new(vk::PipelineStageFlags2::COMPUTE_SHADER, access)
}

/// A barrier from `src` to `dst` on every memory.
fn memory_barrier(rec: &mut Recording<'_>, src: Scope, dst: Scope) {
    rec.barrier(&Barriers {
        memory: &[MemoryBarrier { src, dst }],
        ..Barriers::default()
    });
}

/// What one compute dispatch wrote, for the next to read.
fn compute_to_compute(rec: &mut Recording<'_>) {
    memory_barrier(
        rec,
        compute(vk::AccessFlags2::SHADER_WRITE),
        compute(vk::AccessFlags2::SHADER_READ),
    );
}

/// `aspect` of `count` mip levels from `base`, one layer.
fn mips(aspect: vk::ImageAspectFlags, base: u32, count: u32) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: aspect,
        base_mip_level: base,
        level_count: count,
        base_array_layer: 0,
        layer_count: 1,
    }
}

/// A 2D view of `range` of `image`.
fn view_of(image: Image, range: vk::ImageSubresourceRange) -> ViewDesc {
    ViewDesc {
        range: Some(range),
        ..ViewDesc::d2(image)
    }
}

impl Occlusion {
    /// The pipelines, their layouts and the visibility buffer; the pyramid
    /// comes with [`Self::resize`].
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn new(device: &majestix_vk::Device, frames: usize) -> anyhow::Result<Self> {
        use vk::DescriptorType as Ty;
        let reduce_layout = set_layout(device, &[Ty::COMBINED_IMAGE_SAMPLER, Ty::STORAGE_IMAGE])?;
        // `occlusion.glsl`'s bindings.
        let cull_layout = set_layout(
            device,
            &[
                Ty::STORAGE_BUFFER,
                Ty::STORAGE_BUFFER,
                Ty::STORAGE_BUFFER,
                Ty::COMBINED_IMAGE_SAMPLER,
                Ty::STORAGE_BUFFER,
                Ty::STORAGE_BUFFER,
                Ty::STORAGE_BUFFER,
            ],
        )?;
        let reduce_pipeline_layout = pipeline_layout(device, reduce_layout, HIZ_PUSH_SIZE)?;
        let cull_pipeline_layout = pipeline_layout(device, cull_layout, CULL_PUSH_SIZE)?;
        Ok(Self {
            device: device.clone(),
            reduce_layout,
            cull_layout,
            reduce_pipeline_layout,
            cull_pipeline_layout,
            hiz: compute_pipeline(device, reduce_pipeline_layout, &HIZ_SPV)?,
            select: compute_pipeline(device, cull_pipeline_layout, &SELECT_SPV)?,
            cull: compute_pipeline(device, cull_pipeline_layout, &CULL_SPV)?,
            compact: compute_pipeline(device, cull_pipeline_layout, &COMPACT_SPV)?,
            sampler: create_sampler(
                device,
                vk::Filter::NEAREST,
                true,
                vk::SamplerAddressMode::CLAMP_TO_EDGE,
            )?,
            cull_sets: vec![None; frames],
            visible: create_visible(device, MIN_SLOTS)?,
            pyramid: None,
        })
    }

    /// Whether frame slot `frame` can cull: its set names the pyramid. Not
    /// in a frame whose targets were rebuilt after [`Self::prepare`] (the
    /// set retired with the old pyramid); that frame draws everything.
    pub(crate) fn ready(&self, frame: usize) -> bool {
        self.pyramid.is_some()
            && self.cull_sets[frame]
                .as_ref()
                .is_some_and(|(set, _)| self.device.is_live(set))
    }

    /// Builds the pyramid for a new depth buffer `depth` of `screen`'s
    /// size, which must be sampled.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn resize(&mut self, depth: Image, screen: vk::Extent2D) -> anyhow::Result<()> {
        self.release_sized();
        if screen.width == 0 || screen.height == 0 {
            return Ok(());
        }
        let count = level_count(screen);
        let base = base_size(screen);
        let image = self.device.create_image(&ImageDesc {
            mips: count,
            ..ImageDesc::d2(
                vk::Format::R32_SFLOAT,
                base.width,
                base.height,
                vk::ImageUsageFlags::STORAGE | vk::ImageUsageFlags::SAMPLED,
            )
        })?;
        let mut views = Vec::with_capacity(count as usize + 2);
        let mut sets = Vec::with_capacity(count as usize);
        if let Err(e) = self.build(image, depth, count, &mut views, &mut sets) {
            for set in sets {
                self.device.retire(set);
            }
            for view in views {
                self.device.retire(view);
            }
            self.device.retire(image);
            return Err(e);
        }
        let (Some(depth_view), Some(whole)) = (views.pop(), views.pop()) else {
            unreachable!("`build` made both views");
        };
        self.pyramid = Some(Pyramid {
            image,
            levels: views,
            whole,
            depth: depth_view,
            depth_image: depth,
            reduce_sets: sets,
            screen,
        });
        Ok(())
    }

    /// The pyramid's views into `views` (one per level of its `count`, all
    /// levels, the depth's) and one set per level into `sets`; on an error
    /// what it made is left there.
    fn build(
        &self,
        image: Image,
        depth: Image,
        count: u32,
        views: &mut Vec<ImageView>,
        sets: &mut Vec<DescriptorSet>,
    ) -> anyhow::Result<()> {
        let device = &self.device;
        let color = vk::ImageAspectFlags::COLOR;
        for level in 0..count {
            views.push(device.create_image_view(&view_of(image, mips(color, level, 1)))?);
        }
        views.push(device.create_image_view(&ViewDesc::d2(image))?);
        let depth_aspect = vk::ImageAspectFlags::DEPTH;
        views.push(device.create_image_view(&view_of(depth, mips(depth_aspect, 0, 1)))?);
        let depth_view = views[count as usize + 1];
        for level in 0..count as usize {
            let (src, layout) = match level {
                0 => (depth_view, vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL),
                _ => (views[level - 1], vk::ImageLayout::GENERAL),
            };
            let writes = [
                Write::new(
                    0,
                    Descriptor::Sampled {
                        view: src,
                        sampler: self.sampler,
                        layout,
                    },
                ),
                Write::new(
                    1,
                    Descriptor::Image {
                        view: views[level],
                        layout: vk::ImageLayout::GENERAL,
                    },
                ),
            ];
            sets.push(device.create_descriptor_set(self.reduce_layout, &writes)?);
        }
        Ok(())
    }

    /// Retires the pyramid; frames in flight keep reading it.
    pub(crate) fn release_sized(&mut self) {
        let Some(pyramid) = self.pyramid.take() else {
            return;
        };
        let device = &self.device;
        for set in pyramid.reduce_sets {
            device.retire(set);
        }
        for view in pyramid
            .levels
            .into_iter()
            .chain([pyramid.whole, pyramid.depth])
        {
            device.retire(view);
        }
        device.retire(pyramid.image);
    }

    /// Points frame slot `frame`'s set at its draw buffers, making room for
    /// `slots` sections first. Call once its fence signalled.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn prepare(
        &mut self,
        frame: usize,
        slots: u32,
        buffers: crate::cull::indirect::CullingBuffers,
    ) -> anyhow::Result<()> {
        if slots > self.visible.slots {
            // Only while a world loads, a few times at most; the old one
            // retires, so frames in flight keep writing it.
            let grown = create_visible(&self.device, slots.next_power_of_two())?;
            let old = std::mem::replace(&mut self.visible, grown);
            self.device.retire(old.buffer);
        }
        let Some(pyramid) = &self.pyramid else {
            return Ok(());
        };
        let visible = self.visible.buffer;
        let named = [
            buffers.commands,
            buffers.bounds,
            visible,
            buffers.keep,
            buffers.runs,
            buffers.counts,
        ];
        let key = (named, pyramid.whole);
        let slot = &mut self.cull_sets[frame];
        if slot
            .as_ref()
            .is_some_and(|(set, was)| *was == key && self.device.is_live(set))
        {
            return Ok(());
        }
        let buffer = |binding, buffer| Write::new(binding, Descriptor::buffer(buffer));
        let writes = [
            buffer(0, buffers.commands),
            buffer(1, buffers.bounds),
            buffer(2, visible),
            Write::new(
                3,
                Descriptor::Sampled {
                    view: pyramid.whole,
                    sampler: self.sampler,
                    layout: vk::ImageLayout::GENERAL,
                },
            ),
            buffer(4, buffers.keep),
            buffer(5, buffers.runs),
            buffer(6, buffers.counts),
        ];
        let set = self
            .device
            .create_descriptor_set(self.cull_layout, &writes)?;
        if let Some((old, _)) = slot.replace((set, key)) {
            self.device.retire(old);
        }
        Ok(())
    }

    /// Picks phase 1's draws among `count` in `runs` runs: the ones visible
    /// last frame. Outside a render pass, before the frame's first draw.
    pub(crate) fn record_select(
        &mut self,
        rec: &mut Recording<'_>,
        frame: usize,
        (count, runs): (u32, u32),
    ) {
        if !self.visible.cleared {
            self.visible.cleared = true;
            rec.fill_buffer(self.visible.buffer, 0, vk::WHOLE_SIZE, 0);
            memory_barrier(
                rec,
                Scope::new(
                    vk::PipelineStageFlags2::ALL_TRANSFER,
                    vk::AccessFlags2::TRANSFER_WRITE,
                ),
                compute(vk::AccessFlags2::SHADER_READ),
            );
        }
        // The last frame's results.
        compute_to_compute(rec);
        let words = push(glam::Mat4::default(), count, [0.0; 2], 0);
        let groups = count.div_ceil(DRAWS_PER_GROUP);
        self.dispatch(rec, self.select, frame, &words, groups);
        self.record_compact(rec, frame, (count, runs), 0);
        memory_barrier(
            rec,
            compute(vk::AccessFlags2::SHADER_WRITE),
            Scope::new(
                vk::PipelineStageFlags2::DRAW_INDIRECT | vk::PipelineStageFlags2::COMPUTE_SHADER,
                vk::AccessFlags2::INDIRECT_COMMAND_READ | vk::AccessFlags2::SHADER_READ,
            ),
        );
    }

    /// Packs phase `phase`'s kept draws, after a barrier for what picked them.
    fn record_compact(
        &self,
        rec: &mut Recording<'_>,
        frame: usize,
        (count, runs): (u32, u32),
        phase: u32,
    ) {
        compute_to_compute(rec);
        let words = push(glam::Mat4::default(), count, [0.0; 2], phase);
        self.dispatch(rec, self.compact, frame, &words, runs);
    }

    /// Builds the pyramid from the depth phase 1 left and picks phase 2's
    /// draws. Between the render passes of the two phases; the depth buffer
    /// in `DEPTH_STENCIL_READ_ONLY_OPTIMAL`.
    pub(crate) fn record_cull(
        &self,
        rec: &mut Recording<'_>,
        frame: usize,
        (count, runs): (u32, u32),
        view_proj: &glam::Mat4,
    ) {
        let Some(pyramid) = &self.pyramid else {
            return;
        };
        let levels = pyramid.levels.len().wrapping_as::<u32>();
        let read_only = vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL;
        let before =
            vk::PipelineStageFlags2::ALL_GRAPHICS | vk::PipelineStageFlags2::COMPUTE_SHADER;
        rec.barrier(&Barriers {
            images: &[
                // Phase 1's depth, for level 0.
                ImageBarrier {
                    range: Some(mips(vk::ImageAspectFlags::DEPTH, 0, 1)),
                    ..ImageBarrier::whole(
                        pyramid.depth_image,
                        Scope::new(before, vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE),
                        compute(vk::AccessFlags2::SHADER_READ),
                        read_only,
                        read_only,
                    )
                },
                // Last frame's pyramid is rewritten whole.
                ImageBarrier::whole(
                    pyramid.image,
                    Scope::new(before, vk::AccessFlags2::NONE),
                    compute(vk::AccessFlags2::SHADER_WRITE | vk::AccessFlags2::SHADER_READ),
                    vk::ImageLayout::UNDEFINED,
                    vk::ImageLayout::GENERAL,
                ),
            ],
            ..Barriers::default()
        });
        rec.bind_compute_pipeline(self.hiz);
        for level in 0..levels {
            let dst = pyramid.size(level);
            let src = if level == 0 {
                pyramid.screen
            } else {
                pyramid.size(level - 1)
            };
            rec.bind_descriptor_sets(
                vk::PipelineBindPoint::COMPUTE,
                self.reduce_pipeline_layout,
                0,
                &[pyramid.reduce_sets[level as usize]],
                &[],
            );
            let sizes = [dst.width, dst.height, src.width, src.height]
                .map(miraculix::cast::Cast::wrapping_as::<i32>);
            rec.push_constants(
                self.reduce_pipeline_layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &sizes,
            );
            rec.dispatch(
                dst.width.div_ceil(HIZ_GROUP),
                dst.height.div_ceil(HIZ_GROUP),
                1,
            );
            compute_to_compute(rec);
        }
        let screen = [
            pyramid.screen.width.nearest_as::<f32>(),
            pyramid.screen.height.nearest_as::<f32>(),
        ];
        let words = push(*view_proj, count, screen, levels);
        let groups = count.div_ceil(DRAWS_PER_GROUP);
        self.dispatch(rec, self.cull, frame, &words, groups);
        self.record_compact(rec, frame, (count, runs), 1);
        // Phase 2 reads the commands, and writes the depth this read.
        memory_barrier(
            rec,
            compute(vk::AccessFlags2::SHADER_WRITE),
            Scope::new(
                vk::PipelineStageFlags2::DRAW_INDIRECT
                    | vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS
                    | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
                vk::AccessFlags2::INDIRECT_COMMAND_READ,
            ),
        );
    }

    /// Runs `pipeline` in `groups` workgroups with the push constants
    /// `push`, on frame slot `frame`'s set; without one, nothing.
    fn dispatch(
        &self,
        rec: &mut Recording<'_>,
        pipeline: Pipeline,
        frame: usize,
        push: &[u32; 20],
        groups: u32,
    ) {
        let Some((set, _)) = self.cull_sets[frame] else {
            return;
        };
        rec.bind_compute_pipeline(pipeline);
        rec.bind_descriptor_sets(
            vk::PipelineBindPoint::COMPUTE,
            self.cull_pipeline_layout,
            0,
            &[set],
            &[],
        );
        rec.push_constants(
            self.cull_pipeline_layout,
            vk::ShaderStageFlags::COMPUTE,
            0,
            push,
        );
        if groups > 0 {
            rec.dispatch(groups, 1, 1);
        }
    }
}

/// `occlusion.glsl`'s push constants as words: `view_proj`, `screen`, `count`, `extra`.
fn push(view_proj: glam::Mat4, count: u32, screen: [f32; 2], extra: u32) -> [u32; 20] {
    let mut words = [0u32; 20];
    for (word, value) in words.iter_mut().zip(view_proj.to_cols_array()) {
        *word = value.to_bits();
    }
    words[16] = screen[0].to_bits();
    words[17] = screen[1].to_bits();
    words[18] = count;
    words[19] = extra;
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_reach_one_texel() {
        let at = |width, height| level_count(vk::Extent2D { width, height });
        // 1920x1080 at level 0, down to 1x1 at level 10.
        assert_eq!(at(3840, 2160), 11);
        assert_eq!(at(2, 2), 1);
        assert_eq!(at(5, 1), 2);
        assert_eq!(at(1, 1), 1);
    }

    #[test]
    fn push_constants_match_the_shader() {
        assert_eq!(
            (std::mem::size_of::<[u32; 20]>()).wrapping_as::<u32>(),
            CULL_PUSH_SIZE
        );
        let words = push(glam::Mat4::IDENTITY, 7, [3.0, 4.0], 9);
        assert_eq!(f32::from_bits(words[0]), 1.0);
        assert_eq!(f32::from_bits(words[17]), 4.0);
        assert_eq!((words[18], words[19]), (7, 9));
    }
}
