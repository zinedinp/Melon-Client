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

use majestix_core::backend::{
    Backend, Barrier, Buffer as _, Commands, Compute, Device as _, Recording as _, Resource, Shader,
};
use majestix_core::desc::{
    Access, BindingKind, BufferDesc, BufferUsage, Extent, Format, LayoutEntry, SamplerDesc,
    TextureDesc, TextureUsage,
};

use miraculix::cast::Cast;

/// The culling's shaders.
pub(crate) struct Shaders<'a, B: Backend> {
    /// `hiz.comp`: level 0 from the depth buffer.
    pub hiz: &'a B::ShaderCode,
    /// `hiz.comp` with `FROM_LEVEL`: a level from the one before.
    pub hiz_level: &'a B::ShaderCode,
    /// `occlusion.comp` with `SELECT`, and without.
    pub select: &'a B::ShaderCode,
    pub cull: &'a B::ShaderCode,
    pub compact: &'a B::ShaderCode,
}

impl<B: Backend> Shaders<'static, B> {
    /// Melon's, from `code` for `device`.
    pub(crate) fn of(device: &B::Device, code: crate::shaders::Code<B>) -> Self {
        use crate::shaders::Shader as Name;
        Self {
            hiz: code(device, Name::HizComp),
            hiz_level: code(device, Name::HizLevelComp),
            select: code(device, Name::OcclusionSelectComp),
            cull: code(device, Name::OcclusionComp),
            compact: code(device, Name::CompactComp),
        }
    }
}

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

const fn entry(binding: u32, kind: BindingKind) -> LayoutEntry {
    LayoutEntry { binding, kind }
}

/// `hiz.comp`'s set: the depth buffer sampled, level 0 written.
const FROM_DEPTH: [LayoutEntry; 2] = [
    entry(0, BindingKind::SampledTexture),
    entry(1, BindingKind::StorageTexture),
];
/// With `FROM_LEVEL`: the level before read, the level written.
const FROM_LEVEL: [LayoutEntry; 2] = [
    entry(0, BindingKind::StorageTexture),
    entry(1, BindingKind::StorageTexture),
];
/// `occlusion.glsl`'s bindings.
const CULL: [LayoutEntry; 7] = [
    entry(0, BindingKind::Storage),
    entry(1, BindingKind::Storage),
    entry(2, BindingKind::Storage),
    entry(3, BindingKind::SampledTexture),
    entry(4, BindingKind::Storage),
    entry(5, BindingKind::Storage),
    entry(6, BindingKind::Storage),
];

/// Whether the switches turn the culling on.
pub(crate) fn wanted() -> bool {
    melon_base::gfx::switches::get().occlusion
}

/// Each section's visibility from the last frame that tested it, by slot.
struct Visible<B: Backend> {
    buffer: B::Buffer,
    slots: u32,
    /// Whether it was zeroed since it was made.
    cleared: bool,
}

/// The depth pyramid and the sets that build it, sized with the screen.
struct Pyramid<B: Backend> {
    texture: B::Texture,
    levels: u32,
    /// One per level: the level before it (the depth for level 0) into it.
    reduce_sets: Vec<B::BindSet>,
    screen: Extent,
}

impl<B: Backend> Pyramid<B> {
    /// Level `level`'s size, as mip levels are sized.
    fn size(&self, level: u32) -> Extent {
        let base = base_size(self.screen);
        Extent {
            width: (base.width >> level).max(1),
            height: (base.height >> level).max(1),
            depth: 1,
        }
    }
}

/// Level 0's size: half the screen's, rounded down.
fn base_size(screen: Extent) -> Extent {
    Extent {
        width: (screen.width / 2).max(1),
        height: (screen.height / 2).max(1),
        depth: 1,
    }
}

/// Levels from level 0 down to one texel, at most [`MAX_LEVELS`].
fn level_count(screen: Extent) -> u32 {
    let base = base_size(screen);
    let side = base.width.max(base.height);
    side.bit_width().min(MAX_LEVELS)
}

/// What a frame slot's cull set names: the draw buffers with the
/// visibility buffer, and the pyramid.
type CullKey<B> = ([<B as Backend>::Buffer; 6], <B as Backend>::Texture);

pub(crate) struct Occlusion<B: Backend> {
    device: B::Device,
    hiz: B::Pipeline,
    hiz_level: B::Pipeline,
    select: B::Pipeline,
    cull: B::Pipeline,
    compact: B::Pipeline,
    sampler: B::Sampler,
    /// One per frame in flight, made again when what it names changes.
    cull_sets: Vec<Option<(B::BindSet, CullKey<B>)>>,
    visible: Visible<B>,
    pyramid: Option<Pyramid<B>>,
}

/// `code`'s compute pipeline with one set of `set` and `push` bytes of
/// push constants.
fn compute_pipeline<B: Backend>(
    device: &B::Device,
    code: &B::ShaderCode,
    set: &[LayoutEntry],
    push: u32,
) -> anyhow::Result<B::Pipeline> {
    Ok(device.create_compute_pipeline(&Compute {
        shader: Shader::new(code),
        sets: &[set],
        push,
    })?)
}

/// Room for `slots` sections' visibility, in VRAM.
fn create_visible<B: Backend>(device: &B::Device, slots: u32) -> anyhow::Result<Visible<B>> {
    let buffer = device.create_buffer(&BufferDesc::new(
        u64::from(slots) * 4,
        BufferUsage::STORAGE | BufferUsage::COPY_DST,
    ))?;
    Ok(Visible {
        buffer,
        slots,
        cleared: false,
    })
}

/// What one compute dispatch wrote, for the next to read.
fn compute_to_compute<B: Backend>(rec: &mut B::Recording<'_>) {
    rec.barrier(&[Barrier::memory(Access::STORAGE_WRITE, Access::STORAGE_READ)]);
}

/// `buffer`, all of it, as a storage buffer.
fn storage<B: Backend>(buffer: B::Buffer) -> Resource<B> {
    Resource::Storage {
        buffer,
        offset: 0,
        size: buffer.size(),
    }
}

impl<B: Backend> Occlusion<B> {
    /// The pipelines and the visibility buffer; the pyramid comes with
    /// [`Self::resize`].
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn new(
        device: &B::Device,
        frames: usize,
        shaders: &Shaders<'_, B>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            device: device.clone(),
            hiz: compute_pipeline::<B>(device, shaders.hiz, &FROM_DEPTH, HIZ_PUSH_SIZE)?,
            hiz_level: compute_pipeline::<B>(
                device,
                shaders.hiz_level,
                &FROM_LEVEL,
                HIZ_PUSH_SIZE,
            )?,
            select: compute_pipeline::<B>(device, shaders.select, &CULL, CULL_PUSH_SIZE)?,
            cull: compute_pipeline::<B>(device, shaders.cull, &CULL, CULL_PUSH_SIZE)?,
            compact: compute_pipeline::<B>(device, shaders.compact, &CULL, CULL_PUSH_SIZE)?,
            sampler: device.create_sampler(&SamplerDesc::default())?,
            cull_sets: (0..frames).map(|_| None).collect(),
            visible: create_visible::<B>(device, MIN_SLOTS)?,
            pyramid: None,
        })
    }

    /// Whether frame slot `frame` can cull: its set names the pyramid. Not
    /// in a frame whose targets were rebuilt after [`Self::prepare`] (the
    /// set ended with the old pyramid); that frame draws everything.
    pub(crate) fn ready(&self, frame: usize) -> bool {
        self.pyramid.is_some()
            && self.cull_sets[frame]
                .as_ref()
                .is_some_and(|(set, _)| self.device.is_live_set(set))
    }

    /// Builds the pyramid for a new depth buffer `depth` of `screen`'s
    /// size, which is sampled after the pass that keeps it.
    ///
    /// # Errors
    ///
    /// Out of memory.
    pub(crate) fn resize(&mut self, depth: B::Texture, screen: Extent) -> anyhow::Result<()> {
        self.release_sized();
        if screen.width == 0 || screen.height == 0 {
            return Ok(());
        }
        let levels = level_count(screen);
        let base = base_size(screen);
        let texture = self.device.create_texture(&TextureDesc {
            mips: levels,
            ..TextureDesc::d2(
                Format::R32Sfloat,
                base.width,
                base.height,
                TextureUsage::STORAGE | TextureUsage::SAMPLED,
            )
        })?;
        let mut sets = Vec::with_capacity(levels as usize);
        if let Err(e) = self.build(texture, depth, levels, &mut sets) {
            for set in sets {
                self.device.retire_bind_set(set);
            }
            self.device.retire_texture(texture);
            return Err(e);
        }
        self.pyramid = Some(Pyramid {
            texture,
            levels,
            reduce_sets: sets,
            screen,
        });
        Ok(())
    }

    /// One set per level of the pyramid's `levels` into `sets`; on an
    /// error what it made is left there.
    fn build(
        &self,
        texture: B::Texture,
        depth: B::Texture,
        levels: u32,
        sets: &mut Vec<B::BindSet>,
    ) -> anyhow::Result<()> {
        for level in 0..levels {
            let (layout, src) = match level {
                0 => (
                    &FROM_DEPTH,
                    Resource::Sampled {
                        texture: depth,
                        sampler: self.sampler,
                    },
                ),
                _ => (
                    &FROM_LEVEL,
                    Resource::Image {
                        texture,
                        mip: level - 1,
                    },
                ),
            };
            let dst = Resource::Image {
                texture,
                mip: level,
            };
            sets.push(self.device.create_bind_set(layout, &[(0, src), (1, dst)])?);
        }
        Ok(())
    }

    /// Retires the pyramid; frames in flight keep reading it.
    pub(crate) fn release_sized(&mut self) {
        let Some(pyramid) = self.pyramid.take() else {
            return;
        };
        for set in pyramid.reduce_sets {
            self.device.retire_bind_set(set);
        }
        self.device.retire_texture(pyramid.texture);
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
        buffers: crate::cull::indirect::CullingBuffers<B>,
    ) -> anyhow::Result<()> {
        if slots > self.visible.slots {
            // Only while a world loads, a few times at most; the old one
            // retires, so frames in flight keep writing it.
            let grown = create_visible::<B>(&self.device, slots.next_power_of_two())?;
            let old = std::mem::replace(&mut self.visible, grown);
            self.device.retire_buffer(old.buffer);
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
        let key = (named, pyramid.texture);
        let slot = &mut self.cull_sets[frame];
        if slot
            .as_ref()
            .is_some_and(|(set, was)| *was == key && self.device.is_live_set(set))
        {
            return Ok(());
        }
        let resources = [
            (0, storage(buffers.commands)),
            (1, storage(buffers.bounds)),
            (2, storage(visible)),
            (
                3,
                Resource::Sampled {
                    texture: pyramid.texture,
                    sampler: self.sampler,
                },
            ),
            (4, storage(buffers.keep)),
            (5, storage(buffers.runs)),
            (6, storage(buffers.counts)),
        ];
        let set = self.device.create_bind_set(&CULL, &resources)?;
        if let Some((old, _)) = slot.replace((set, key)) {
            self.device.retire_bind_set(old);
        }
        Ok(())
    }

    /// Picks phase 1's draws among `count` in `runs` runs: the ones visible
    /// last frame. Outside a render pass, before the frame's first draw.
    pub(crate) fn record_select(
        &mut self,
        rec: &mut B::Recording<'_>,
        frame: usize,
        (count, runs): (u32, u32),
    ) {
        if !self.visible.cleared {
            self.visible.cleared = true;
            let buffer = self.visible.buffer;
            rec.fill_buffer(buffer, 0, buffer.size(), 0);
            rec.barrier(&[Barrier::buffer(
                buffer,
                Access::COPY_WRITE,
                Access::STORAGE_READ,
            )]);
        }
        // The last frame's results.
        compute_to_compute::<B>(rec);
        let words = push(glam::Mat4::default(), count, [0.0; 2], 0);
        let groups = count.div_ceil(DRAWS_PER_GROUP);
        self.dispatch(rec, self.select, frame, &words, groups);
        self.record_compact(rec, frame, (count, runs), 0);
        rec.barrier(&[Barrier::memory(
            Access::STORAGE_WRITE,
            Access::INDIRECT_READ | Access::STORAGE_READ,
        )]);
    }

    /// Packs phase `phase`'s kept draws, after a barrier for what picked them.
    fn record_compact(
        &self,
        rec: &mut B::Recording<'_>,
        frame: usize,
        (count, runs): (u32, u32),
        phase: u32,
    ) {
        compute_to_compute::<B>(rec);
        let words = push(glam::Mat4::default(), count, [0.0; 2], phase);
        self.dispatch(rec, self.compact, frame, &words, runs);
    }

    /// Builds the pyramid from the depth phase 1 left and picks phase 2's
    /// draws. Between the render passes of the two phases, which leave the
    /// depth buffer to be sampled and take it back.
    pub(crate) fn record_cull(
        &self,
        rec: &mut B::Recording<'_>,
        frame: usize,
        (count, runs): (u32, u32),
        view_proj: &glam::Mat4,
    ) {
        let Some(pyramid) = &self.pyramid else {
            return;
        };
        // Last frame's pyramid is built again whole; each level reads the
        // one before as a storage image.
        rec.barrier(&[Barrier::discard(
            pyramid.texture,
            Access::SAMPLED_READ,
            Access::STORAGE_WRITE | Access::STORAGE_READ,
        )]);
        rec.bind_compute_pipeline(self.hiz);
        for level in 0..pyramid.levels {
            if level == 1 {
                rec.bind_compute_pipeline(self.hiz_level);
            }
            let dst = pyramid.size(level);
            let src = if level == 0 {
                pyramid.screen
            } else {
                pyramid.size(level - 1)
            };
            rec.bind_set(0, &pyramid.reduce_sets[level as usize], &[]);
            let sizes = [dst.width, dst.height, src.width, src.height]
                .map(miraculix::cast::Cast::wrapping_as::<i32>);
            rec.push(0, &sizes);
            rec.dispatch(
                dst.width.div_ceil(HIZ_GROUP),
                dst.height.div_ceil(HIZ_GROUP),
                1,
            );
            if level + 1 < pyramid.levels {
                compute_to_compute::<B>(rec);
            }
        }
        // `occlusion.comp` samples every level.
        rec.barrier(&[Barrier::texture(
            pyramid.texture,
            Access::STORAGE_WRITE | Access::STORAGE_READ,
            Access::SAMPLED_READ,
        )]);
        let screen = [
            pyramid.screen.width.nearest_as::<f32>(),
            pyramid.screen.height.nearest_as::<f32>(),
        ];
        let words = push(*view_proj, count, screen, pyramid.levels);
        let groups = count.div_ceil(DRAWS_PER_GROUP);
        self.dispatch(rec, self.cull, frame, &words, groups);
        self.record_compact(rec, frame, (count, runs), 1);
        // Phase 2 reads the commands.
        rec.barrier(&[Barrier::memory(
            Access::STORAGE_WRITE,
            Access::INDIRECT_READ,
        )]);
    }

    /// Runs `pipeline` in `groups` workgroups with the push constants
    /// `push`, on frame slot `frame`'s set; without one, nothing.
    fn dispatch(
        &self,
        rec: &mut B::Recording<'_>,
        pipeline: B::Pipeline,
        frame: usize,
        push: &[u32; 20],
        groups: u32,
    ) {
        let Some((set, _)) = &self.cull_sets[frame] else {
            return;
        };
        rec.bind_compute_pipeline(pipeline);
        rec.bind_set(0, set, &[]);
        rec.push(0, push);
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
        let at = |width, height| {
            level_count(Extent {
                width,
                height,
                depth: 1,
            })
        };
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
