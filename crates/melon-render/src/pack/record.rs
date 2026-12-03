//! A pack's frame: its uniform block written, its buffers cleared, then
//! each full-screen pass with the mips it wants; and the set the compose
//! reads the last image with.

use std::time::Instant;

use ash::vk;
use majestix_vk::{Barriers, DescriptorSet, Frame, Image, ImageBarrier, Recording, Scope};
use melon_shaderpack::optifine::programs::Phase;

use melon_shaderpack::optifine::flip::Parity;

use super::shadow::ShadowCamera;
use super::targets::Clear;
use super::uniforms::{self, Value};
use super::{DEPTH_READABLE, PackGpu, READABLE, gbuffers, prelude, standard};
use crate::WorldDraw;
use crate::pack::PackOption;
use miraculix::cast::Cast;

/// `frameCounter` starts over here, as the format has it.
const FRAME_COUNTER_WRAP: u32 = 720_720;
/// `frameTimeCounter` too, in seconds.
const FRAME_TIME_WRAP: f32 = 3600.0;

/// What may have touched a pack image last: sampled, drawn, copied.
const USED: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw()
            | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw()
            | vk::AccessFlags2::TRANSFER_WRITE.as_raw(),
    ),
);
/// What reads it next: sampled, drawn into, copied.
const NEXT: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw()
            | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::SHADER_SAMPLED_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::TRANSFER_READ.as_raw(),
    ),
);
/// An image as a pass's attachment.
const ATTACHMENT: Scope = Scope::new(
    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw(),
    ),
);
const COPY_READ: Scope = Scope::new(
    vk::PipelineStageFlags2::ALL_TRANSFER,
    vk::AccessFlags2::TRANSFER_READ,
);
const COPY_WRITE: Scope = Scope::new(
    vk::PipelineStageFlags2::ALL_TRANSFER,
    vk::AccessFlags2::TRANSFER_WRITE,
);

fn barrier(rec: &mut Recording<'_>, images: &[ImageBarrier]) {
    if !images.is_empty() {
        rec.barrier(&Barriers {
            images,
            ..Barriers::default()
        });
    }
}

/// Clears each of `images` (resting in `from`) to its colour, leaving it
/// readable.
fn clear_colors(
    rec: &mut Recording<'_>,
    images: &[(Image, vk::ClearColorValue)],
    from: vk::ImageLayout,
) {
    let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    let to: Vec<_> = images
        .iter()
        .map(|&(image, _)| ImageBarrier::whole(image, USED, COPY_WRITE, from, dst))
        .collect();
    barrier(rec, &to);
    for &(image, color) in images {
        rec.clear_color_image(image, dst, color, &[image.whole()]);
    }
    let back: Vec<_> = images
        .iter()
        .map(|&(image, _)| ImageBarrier::whole(image, COPY_WRITE, NEXT, dst, READABLE))
        .collect();
    barrier(rec, &back);
}

/// A frame of the pack while it records: its dimension and flip start,
/// where its passes split around the shadow pass and the gbuffers, and
/// its frame slot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PackFrame {
    d: usize,
    v: usize,
    start: Parity,
    /// The first pass after the shadow pass (shadowcomp, prepare), the
    /// first deferred one, and the first composite (or final) one.
    at: [usize; 3],
    slot: usize,
}

/// The depth images' copy region, whole.
fn depth_copy(extent: vk::Extent3D) -> vk::ImageCopy {
    let layers = vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::DEPTH,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    };
    vk::ImageCopy {
        src_subresource: layers,
        src_offset: vk::Offset3D::default(),
        dst_subresource: layers,
        dst_offset: vk::Offset3D::default(),
        extent,
    }
}

/// Depth images' scopes: drawn into or sampled, and copied.
const DEPTH_USED: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw()
            | vk::AccessFlags2::TRANSFER_WRITE.as_raw(),
    ),
);
const DEPTH_NEXT: Scope = Scope::new(
    vk::PipelineStageFlags2::from_raw(
        vk::PipelineStageFlags2::EARLY_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS.as_raw()
            | vk::PipelineStageFlags2::VERTEX_SHADER.as_raw()
            | vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw()
            | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw(),
    ),
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::SHADER_SAMPLED_READ.as_raw()
            | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE.as_raw()
            | vk::AccessFlags2::TRANSFER_READ.as_raw(),
    ),
);

impl PackGpu {
    /// Writes the frame's uniform blocks and lightmap: the screen and the
    /// frame's counters, the world's uniforms when there is one, and the
    /// pack's own on top; `lightmap` is the frame's (`globals.rs`'s
    /// table: sky down, block across).
    pub(crate) fn prepare(
        &mut self,
        frame: &Frame<'_>,
        world: Option<&WorldDraw>,
        (aspect, lightmap): (f32, &[[u32; 4]; 64]),
    ) {
        let now = Instant::now();
        let frame_time = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        let counter = self.frames;
        self.frames = (self.frames + 1) % FRAME_COUNTER_WRAP;
        let elapsed = now.duration_since(self.loaded).as_secs_f32() % FRAME_TIME_WRAP;
        let (Some(own), Some(sized)) = (self.own.as_mut(), self.sized.as_ref()) else {
            return;
        };
        let (w, h) = (
            sized.extent.width.nearest_as::<f32>(),
            sized.extent.height.nearest_as::<f32>(),
        );
        let settings = &self.pack.settings;
        self.shadow = world.map(|w| ShadowCamera::new(settings, w.eye, w.pack.sun_angle));
        let (mut values, block) = match (world, &self.shadow) {
            (Some(world), Some(shadow)) => {
                let (values, block) = standard::standard(
                    world,
                    (aspect, settings.sun_path_rotation, shadow),
                    (
                        &mut own.history,
                        standard::HalfLives {
                            eye_brightness: settings.eye_brightness_half_life,
                            wetness: settings.wetness_half_life,
                            dryness: settings.dryness_half_life,
                        },
                    ),
                    frame_time,
                );
                (values, Some(block))
            }
            _ => (std::collections::HashMap::default(), None),
        };
        if let Some(world) = world {
            held(
                &mut values,
                &world.pack,
                (&self.pack.ids, own.options.on(PackOption::OldHandLight)),
            );
        }
        values.insert("viewWidth", Value::Float(w));
        values.insert("viewHeight", Value::Float(h));
        values.insert("aspectRatio", Value::Float(w / h));
        values.insert("frameCounter", Value::Int(counter.wrapping_as::<i32>()));
        values.insert("frameTime", Value::Float(frame_time));
        values.insert("frameTimeCounter", Value::Float(elapsed));
        let mut customs = std::collections::HashMap::default();
        own.customs
            .evaluate(&values, &mut customs, (&mut own.history, frame_time));
        let (pack_block, frame_block) = own.uniforms.blocks(frame);
        uniforms::fill(&self.pack.interface, pack_block, |name| {
            customs.get(name).or_else(|| values.get(name)).copied()
        });
        // Once in a world: what the pack reads that Melon doesn't give
        // (or a custom uniform that didn't evaluate) reads zero.
        if world.is_some() && !own.options.on(PackOption::UnfilledLogged) {
            own.options.set(PackOption::UnfilledLogged, true);
            let unfilled = uniforms::unfilled(&self.pack.interface, |name| {
                customs.contains_key(name) || values.contains_key(name)
            });
            if !unfilled.is_empty() {
                melon_base::warn!(
                    "Shader pack: {} uniforms read zero (not given yet): {}",
                    unfilled.len(),
                    unfilled.join(", ")
                );
            }
        }
        if let Some(mut block) = block {
            block.block_ids = own.block_table;
            block.options[0] = i32::from(own.options.on(PackOption::Unshaded));
            block.options[1] = i32::from(own.options.on(PackOption::SeparateAo));
            let bytes = block.bytes();
            frame_block[..bytes.len()].copy_from_slice(&bytes);
        }
        let texels = own.lightmap_texels.get_mut(frame);
        for (i, word) in lightmap.iter().flatten().enumerate() {
            texels[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
    }

    /// Starts the frame's passes for frame slot `slot`: the images set up,
    /// the lightmap copied in, the buffers and the depth cleared (`fog` is
    /// `gcolor`'s clear), then the passes before the gbuffers. `None`
    /// before the first resize or every pipeline.
    pub(crate) fn begin_frame(
        &self,
        rec: &mut Recording<'_>,
        slot: usize,
        fog: [f32; 4],
    ) -> Option<PackFrame> {
        if !self.ready() {
            return None;
        }
        let (own, sized) = (self.own.as_ref()?, self.sized.as_ref()?);
        let d = self.dimension.1;
        let (_, starts) = &own.plans[d];
        let v = self.start.get() % starts.len();
        let start = starts[v];
        let passes = &self.pack.dimensions[d].passes;
        let first = |phase: Phase| {
            passes
                .iter()
                .position(|(p, _)| *p >= phase)
                .unwrap_or(passes.len())
        };
        let frame = PackFrame {
            d,
            v,
            start,
            at: [
                first(Phase::ShadowComp),
                first(Phase::Deferred),
                first(Phase::Composite),
            ],
            slot,
        };
        if self.needs_init.replace(false) {
            self.init(rec);
        }
        self.upload_lightmap(rec);
        // The buffers cleared each frame: the images the frame draws first.
        let clears: Vec<(Image, vk::ClearColorValue)> = sized
            .buffers
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let b = b.as_ref()?;
                let color = match b.format.clear? {
                    Clear::Color(color) => color,
                    Clear::Fog => vk::ClearColorValue { float32: fog },
                };
                Some((b.halves[start.newer(i.wrapping_as::<u32>())].image, color))
            })
            .collect();
        clear_colors(rec, &clears, READABLE);
        Self::clear_depth(rec, sized.depths[0].image);
        self.run(rec, &frame, 0..frame.at[0]);
        Some(frame)
    }

    /// After the shadow pass: shadowcomp and prepare.
    pub(crate) fn after_shadow(&self, rec: &mut Recording<'_>, frame: &PackFrame) {
        self.run(rec, frame, frame.at[0]..frame.at[1]);
    }

    /// After the gbuffers drawn before them: the depth without the
    /// translucent ones copied (`depthtex1`), then the deferred passes.
    pub(crate) fn after_opaque(&self, rec: &mut Recording<'_>, frame: &PackFrame) {
        self.copy_depth(rec, 0, 1);
        self.run(rec, frame, frame.at[1]..frame.at[2]);
    }

    /// The shadow pass's target, the images it draws into, its depth
    /// (`shadowtex0`) and size; `None` without shadow programs in the
    /// frame's dimension or a world's camera.
    pub(crate) fn shadow_target(
        &self,
        frame: &PackFrame,
    ) -> Option<(&majestix_vk::Target, &[Image], Image, vk::Extent2D)> {
        self.shadow.as_ref()?;
        let g = self.gbuffers()?;
        if g.programs_in(frame.d, gbuffers::SHADOW).is_empty() {
            return None;
        }
        let maps = self.own.as_ref()?.shadow_maps.as_ref()?;
        let target = self.sized.as_ref()?.gbuffers.shadow.as_ref()?;
        Some((
            &target.target,
            &target.colors,
            maps.depths[0].image,
            maps.extent,
        ))
    }

    /// The shadow pass's `projection * view` for draws relative to the
    /// eye's block (`eye_fraction` is where the eye is in it); in the
    /// shadow pipelines the projection is left to the prelude, as the
    /// pushed matrix is the model-view.
    pub(crate) fn shadow_view(&self, eye_fraction: glam::Vec3) -> Option<glam::Mat4> {
        let camera = self.shadow.as_ref()?;
        Some(camera.model_view * glam::Mat4::from_translation(-eye_fraction))
    }

    /// Clears the shadow maps for the frame: the depth to 1, the
    /// shadowcolor buffers to their clears.
    pub(crate) fn clear_shadow(&self, rec: &mut Recording<'_>) {
        let Some(maps) = self.own.as_ref().and_then(|o| o.shadow_maps.as_ref()) else {
            return;
        };
        let colors: Vec<(Image, vk::ClearColorValue)> = maps
            .colors
            .iter()
            .flatten()
            .filter_map(|(format, half)| match format.clear? {
                Clear::Color(color) => Some((half.image, color)),
                Clear::Fog => None,
            })
            .collect();
        clear_colors(rec, &colors, READABLE);
        Self::clear_depth(rec, maps.depths[0].image);
    }

    /// `shadowtex0` into `shadowtex1`: the map without the translucent
    /// draws.
    pub(crate) fn copy_shadow_depth(&self, rec: &mut Recording<'_>) {
        if let Some(maps) = self.own.as_ref().and_then(|o| o.shadow_maps.as_ref()) {
            copy_depth_image(rec, maps.depths[0].image, maps.depths[1].image);
        }
    }

    /// The passes after the gbuffers (composite, final); the next frame's
    /// start; the compose's set.
    pub(crate) fn end_frame(
        &self,
        rec: &mut Recording<'_>,
        frame: &PackFrame,
    ) -> Option<DescriptorSet> {
        let (own, sized) = (self.own.as_ref()?, self.sized.as_ref()?);
        self.run(
            rec,
            frame,
            frame.at[2]..self.pack.dimensions[frame.d].passes.len(),
        );
        let starts = own.plans[frame.d].1.len();
        self.start.set((frame.v + 1) % starts);
        Some(sized.compose[frame.d][frame.v])
    }

    /// The whole frame with nothing drawn by gbuffers.
    #[cfg(test)]
    pub(crate) fn record(
        &self,
        rec: &mut Recording<'_>,
        slot: usize,
        fog: [f32; 4],
    ) -> Option<DescriptorSet> {
        let frame = self.begin_frame(rec, slot, fog)?;
        self.after_shadow(rec, &frame);
        self.snapshot(rec, &frame, crate::pack::gbuffers::OPAQUE);
        self.after_opaque(rec, &frame);
        self.snapshot(rec, &frame, crate::pack::gbuffers::TRANSLUCENT);
        self.end_frame(rec, &frame)
    }

    /// The copies before gbuffers pass `phase`, of every dimension and
    /// start: (the image drawn into, the copy read).
    #[cfg(test)]
    pub(crate) fn snapshot_copies(&self, phase: usize) -> Vec<(Image, Image)> {
        self.sized.as_ref().map_or_default(|s| {
            s.gbuffers
                .snapshots
                .iter()
                .filter(|((_, _, p), _)| *p == phase)
                .flat_map(|(_, copies)| copies.iter().copied())
                .collect()
        })
    }

    /// Before gbuffers pass `phase`: the buffers its programs read of
    /// those it draws into, copied to the other image of each pair, which
    /// they read.
    pub(crate) fn snapshot(&self, rec: &mut Recording<'_>, frame: &PackFrame, phase: usize) {
        let Some(sized) = self.sized.as_ref() else {
            return;
        };
        let Some(copies) = sized.gbuffers.snapshots.get(&(frame.d, frame.v, phase)) else {
            return;
        };
        if copies.is_empty() {
            return;
        }
        let (src_layout, dst_layout) = (
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        let to: Vec<ImageBarrier> = copies
            .iter()
            .flat_map(|&(src, dst)| {
                [
                    ImageBarrier::whole(src, USED, COPY_READ, READABLE, src_layout),
                    ImageBarrier::whole(dst, USED, COPY_WRITE, READABLE, dst_layout),
                ]
            })
            .collect();
        barrier(rec, &to);
        let extent = vk::Extent3D {
            width: sized.extent.width,
            height: sized.extent.height,
            depth: 1,
        };
        for &(src, dst) in copies {
            rec.copy_image(
                src,
                src_layout,
                dst,
                dst_layout,
                &[vk::ImageCopy::default()
                    .src_subresource(crate::post::gpu::COLOR_LAYER)
                    .dst_subresource(crate::post::gpu::COLOR_LAYER)
                    .extent(extent)],
            );
        }
        let back: Vec<ImageBarrier> = copies
            .iter()
            .flat_map(|&(src, dst)| {
                [
                    ImageBarrier::whole(src, COPY_READ, NEXT, src_layout, READABLE),
                    ImageBarrier::whole(dst, COPY_WRITE, NEXT, dst_layout, READABLE),
                ]
            })
            .collect();
        barrier(rec, &back);
    }

    /// The gbuffers pass `phase`'s target for `frame`, the images it draws
    /// into and its depth.
    pub(crate) fn gbuffers_target(
        &self,
        frame: &PackFrame,
        phase: usize,
    ) -> Option<(&majestix_vk::Target, &[Image], Image)> {
        let sized = self.sized.as_ref()?;
        let target = sized.gbuffers.targets.get(&(frame.d, frame.v, phase))?;
        Some((&target.target, &target.colors, sized.depths[0].image))
    }

    /// From now on the draws go to `frame`'s pass `phase` (`None`: no
    /// gbuffers pass is open).
    pub(crate) fn set_drawing(&self, drawing: Option<(&PackFrame, usize)>) {
        self.drawing
            .set(drawing.map(|(f, phase)| (f.d, f.v, phase, f.slot)));
    }

    /// `entityId` and `blockEntityId` of a draw `id` names: the pack's,
    /// else what the format gives the unnamed (block entities' vertices
    /// carry their own).
    pub(crate) fn ids_of(&self, id: crate::PackId) -> [i32; 2] {
        let ids = &self.pack.ids;
        let entity = match id {
            crate::PackId::Entity { kind, .. } => ids.entity(kind),
            crate::PackId::None | crate::PackId::Lit(_) | crate::PackId::BlockEntities => {
                ids.entity("")
            }
        };
        [entity, ids.unnamed_block_entity()]
    }

    /// What the pack asks of block states, for the meshes.
    pub(crate) fn pack_blocks(&self) -> Option<std::sync::Arc<melon_world::terrain::PackBlocks>> {
        self.own.as_ref()?.pack_blocks.clone()
    }

    /// Whether a gbuffers pass is open.
    pub(crate) fn drawing(&self) -> bool {
        self.drawing.get().is_some()
    }

    /// The pipeline drawing `mode` in `layer` as `kind` (of block entities
    /// with the flag) in the open pass.
    pub(crate) fn pipeline_for(
        &self,
        slot: (
            crate::RenderLayer,
            crate::pipeline::world::Mode,
            prelude::DrawKind,
            bool,
        ),
    ) -> Option<majestix_vk::Pipeline> {
        let (d, _, phase, _) = self.drawing.get()?;
        self.gbuffers()?.drawing(d, slot, phase)
    }

    /// shaders.properties' switches; `None` before the pack is set up.
    pub(crate) fn switches(&self) -> Option<melon_shaderpack::ir::Switches> {
        Some(self.own.as_ref()?.switches)
    }

    /// Whether the shadow pass is open.
    pub(crate) fn drawing_shadow(&self) -> bool {
        self.drawing
            .get()
            .is_some_and(|(_, _, phase, _)| phase == gbuffers::SHADOW)
    }

    /// Sets 5 and 6 of `pipeline`, bound: its program's samplers and the
    /// pack's uniforms.
    pub(crate) fn sets_for(&self, pipeline: majestix_vk::Pipeline) -> Option<[DescriptorSet; 2]> {
        let (d, v, phase, slot) = self.drawing.get()?;
        let own = self.own.as_ref()?;
        let layout = crate::pipeline::layout_of(pipeline);
        let program = own.gbuffers.as_ref()?.program_of(layout)?;
        let set = *self
            .sized
            .as_ref()?
            .gbuffers
            .sets
            .get(&(program, d, v, phase))?;
        Some([set, own.uniforms.set(slot)])
    }

    /// Copies depth image `from` into `to` (`depthtex0` to `1` or `2`).
    pub(crate) fn copy_depth(&self, rec: &mut Recording<'_>, from: usize, to: usize) {
        let Some(sized) = self.sized.as_ref() else {
            return;
        };
        copy_depth_image(rec, sized.depths[from].image, sized.depths[to].image);
    }

    /// `image`, a depth resting readable, cleared to 1.
    fn clear_depth(rec: &mut Recording<'_>, image: Image) {
        let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        barrier(
            rec,
            &[ImageBarrier::whole(
                image,
                DEPTH_USED,
                COPY_WRITE,
                DEPTH_READABLE,
                dst,
            )],
        );
        rec.clear_depth_stencil_image(
            image,
            dst,
            vk::ClearDepthStencilValue {
                depth: 1.0,
                stencil: 0,
            },
            &[image.whole()],
        );
        barrier(
            rec,
            &[ImageBarrier::whole(
                image,
                COPY_WRITE,
                DEPTH_NEXT,
                dst,
                DEPTH_READABLE,
            )],
        );
    }

    /// The frame's lightmap texels into the lightmap.
    fn upload_lightmap(&self, rec: &mut Recording<'_>) {
        let (Some(own), Some(slot)) = (self.own.as_ref(), rec.slot()) else {
            return;
        };
        let image = own.lightmap.image;
        let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        barrier(
            rec,
            &[ImageBarrier::whole(image, USED, COPY_WRITE, READABLE, dst)],
        );
        rec.copy_buffer_to_image(
            own.lightmap_texels.buffer(),
            image,
            dst,
            &[vk::BufferImageCopy::default()
                .buffer_offset(own.lightmap_texels.offset(slot))
                .image_subresource(crate::post::gpu::COLOR_LAYER)
                .image_extent(vk::Extent3D {
                    width: 16,
                    height: 16,
                    depth: 1,
                })],
        );
        barrier(
            rec,
            &[ImageBarrier::whole(image, COPY_WRITE, NEXT, dst, READABLE)],
        );
    }

    /// Dimension `frame.d`'s full-screen passes `range`.
    fn run(&self, rec: &mut Recording<'_>, frame: &PackFrame, range: std::ops::Range<usize>) {
        let (Some(own), Some(sized)) = (self.own.as_ref(), self.sized.as_ref()) else {
            return;
        };
        let (d, v) = (frame.d, frame.v);
        let (plan, _) = &own.plans[d];
        let dimension = &self.pack.dimensions[d];
        let extent = sized.extent;
        for i in range {
            let (phase, program) = dimension.passes[i];
            let (Some(set), Some(gpu)) = (&sized.passes[d][i][v], &own.programs[program]) else {
                continue;
            };
            let before = plan.before(frame.start, i);
            let info = &self.pack.programs[program];
            for &m in &info.mipmaps {
                if let Some(Some(b)) = sized.buffers.get(m as usize)
                    && b.format.mipmapped
                {
                    let image = b.halves[before.newer(m)].image;
                    rec.generate_mips(image, (READABLE, USED), (READABLE, NEXT));
                }
            }
            let written: Vec<Image> = if phase == Phase::Final {
                vec![sized.last.image]
            } else {
                info.targets
                    .iter()
                    .filter_map(|&t| {
                        let b = sized.buffers[t as usize].as_ref()?;
                        Some(b.halves[before.older(t)].image)
                    })
                    .collect()
            };
            let attachment = vk::ImageLayout::ATTACHMENT_OPTIMAL;
            let to: Vec<_> = written
                .iter()
                .map(|&image| ImageBarrier::whole(image, USED, ATTACHMENT, READABLE, attachment))
                .collect();
            barrier(rec, &to);
            {
                let mut drawing = rec.begin_pass(&set.target, &[]);
                drawing.set_viewport(
                    0,
                    &[vk::Viewport {
                        x: 0.0,
                        y: 0.0,
                        width: extent.width.nearest_as::<f32>(),
                        height: extent.height.nearest_as::<f32>(),
                        min_depth: 0.0,
                        max_depth: 1.0,
                    }],
                );
                drawing.set_scissor(
                    0,
                    &[vk::Rect2D {
                        offset: vk::Offset2D::default(),
                        extent,
                    }],
                );
                drawing.bind_pipeline(gpu.pipeline);
                drawing.bind_descriptor_sets(
                    vk::PipelineBindPoint::GRAPHICS,
                    gpu.layout,
                    0,
                    &[set.set, own.uniforms.set(frame.slot)],
                    &[],
                );
                drawing.draw(6, 1, 0, 0);
            }
            let back: Vec<_> = written
                .iter()
                .map(|&image| ImageBarrier::whole(image, ATTACHMENT, NEXT, attachment, READABLE))
                .collect();
            barrier(rec, &back);
        }
    }

    /// Every image to a defined start: the buffers to their clears (0
    /// without one), the depths to 1.
    fn init(&self, rec: &mut Recording<'_>) {
        let (Some(own), Some(sized)) = (self.own.as_ref(), self.sized.as_ref()) else {
            return;
        };
        let zero = vk::ClearColorValue { float32: [0.0; 4] };
        let mut colors: Vec<(Image, vk::ClearColorValue)> = sized
            .buffers
            .iter()
            .flatten()
            .flat_map(|b| {
                let color = match b.format.clear {
                    Some(Clear::Color(color)) => color,
                    _ => zero,
                };
                b.halves.iter().map(move |h| (h.image, color))
            })
            .collect();
        colors.push((sized.last.image, zero));
        colors.push((own.lightmap.image, zero));
        let maps = own.shadow_maps.as_ref();
        colors.extend(
            maps.into_iter()
                .flat_map(|m| m.colors.iter().flatten())
                .map(|(_, half)| (half.image, zero)),
        );
        clear_colors(rec, &colors, vk::ImageLayout::UNDEFINED);

        let depths: Vec<Image> = sized
            .depths
            .iter()
            .chain(maps.into_iter().flat_map(|m| &m.depths))
            .map(|d| d.image)
            .chain([own.placeholders.depth.image])
            .collect();
        let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        let to: Vec<_> = depths
            .iter()
            .map(|&image| {
                ImageBarrier::whole(image, USED, COPY_WRITE, vk::ImageLayout::UNDEFINED, dst)
            })
            .collect();
        barrier(rec, &to);
        for &image in &depths {
            rec.clear_depth_stencil_image(
                image,
                dst,
                vk::ClearDepthStencilValue {
                    depth: 1.0,
                    stencil: 0,
                },
                &[image.whole()],
            );
        }
        let back: Vec<_> = depths
            .iter()
            .map(|&image| ImageBarrier::whole(image, COPY_WRITE, DEPTH_NEXT, dst, DEPTH_READABLE))
            .collect();
        barrier(rec, &back);
    }
}

/// Copies depth image `src` into `dst`, both resting readable.
fn copy_depth_image(rec: &mut Recording<'_>, src: Image, dst: Image) {
    let (src_layout, dst_layout) = (
        vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
        vk::ImageLayout::TRANSFER_DST_OPTIMAL,
    );
    barrier(
        rec,
        &[
            ImageBarrier::whole(src, DEPTH_USED, COPY_READ, DEPTH_READABLE, src_layout),
            ImageBarrier::whole(dst, DEPTH_USED, COPY_WRITE, DEPTH_READABLE, dst_layout),
        ],
    );
    rec.copy_image(
        src,
        src_layout,
        dst,
        dst_layout,
        &[depth_copy(src.extent())],
    );
    barrier(
        rec,
        &[
            ImageBarrier::whole(src, COPY_READ, DEPTH_NEXT, src_layout, DEPTH_READABLE),
            ImageBarrier::whole(dst, COPY_WRITE, DEPTH_NEXT, dst_layout, DEPTH_READABLE),
        ],
    );
}

/// `heldItemId`, `heldItemId2`, `heldBlockLightValue` and
/// `heldBlockLightValue2`; with `oldHandLight` the first light is the
/// brighter hand's.
fn held(
    values: &mut rustc_hash::FxHashMap<&'static str, Value>,
    world: &crate::PackWorld,
    (ids, old_hand_light): (&melon_shaderpack::blocks::Ids, bool),
) {
    let [main, off] = world.held_items.map(|name| Value::Int(ids.item(name)));
    values.insert("heldItemId", main);
    values.insert("heldItemId2", off);
    let [main, off] = world.held_light.map(i32::from);
    let first = if old_hand_light { main.max(off) } else { main };
    values.insert("heldBlockLightValue", Value::Int(first));
    values.insert("heldBlockLightValue2", Value::Int(off));
}
