//! A pack's frame: its uniform block written, its buffers cleared, then
//! each full-screen pass with the mips it wants; and the set the compose
//! reads the last image with.
//!
//! Between passes every image rests sampled ([`Access::SAMPLED_READ`]),
//! colour and depth alike.

use std::time::Instant;

use majestix_core::backend::{
    Backend, Barrier, Commands as _, InPass as _, Mapped as _, Recording as _, Slot,
};
use majestix_core::desc::{Access, ClearValue, Extent, Region};
use melon_shaderpack::optifine::programs::Phase;

use melon_shaderpack::optifine::flip::Parity;

use super::shadow::ShadowCamera;
use super::targets::Clear;
use super::uniforms::{self, Value};
use super::{PackGpu, gbuffers, standard};
use crate::WorldDraw;
use crate::pack::PackOption;
use miraculix::cast::Cast;

/// `frameCounter` starts over here, as the format has it.
const FRAME_COUNTER_WRAP: u32 = 720_720;
/// `frameTimeCounter` too, in seconds.
const FRAME_TIME_WRAP: f32 = 3600.0;

/// Clears each of `textures` (last used as `from`) to its colour, leaving
/// it sampled.
fn clear_colors<B: Backend>(
    rec: &mut B::Recording<'_>,
    textures: &[(B::Texture, [f32; 4])],
    from: Access,
) {
    if textures.is_empty() {
        return;
    }
    let to: Vec<Barrier<B>> = textures
        .iter()
        .map(|&(texture, _)| Barrier::discard(texture, from, Access::COPY_WRITE))
        .collect();
    rec.barrier(&to);
    for &(texture, color) in textures {
        rec.clear_texture(texture, ClearValue::Color(color));
    }
    let back: Vec<Barrier<B>> = textures
        .iter()
        .map(|&(texture, _)| Barrier::texture(texture, Access::COPY_WRITE, Access::SAMPLED_READ))
        .collect();
    rec.barrier(&back);
}

/// Clears each of `textures`, depths last used as `from`, to 1, leaving
/// it sampled.
fn clear_depths<B: Backend>(rec: &mut B::Recording<'_>, textures: &[B::Texture], from: Access) {
    if textures.is_empty() {
        return;
    }
    let to: Vec<Barrier<B>> = textures
        .iter()
        .map(|&texture| Barrier::discard(texture, from, Access::COPY_WRITE))
        .collect();
    rec.barrier(&to);
    for &texture in textures {
        rec.clear_texture(texture, ClearValue::Depth(1.0));
    }
    let back: Vec<Barrier<B>> = textures
        .iter()
        .map(|&texture| Barrier::texture(texture, Access::COPY_WRITE, Access::SAMPLED_READ))
        .collect();
    rec.barrier(&back);
}

/// Copies each `(src, dst)` of `pairs` whole, at `extent`; both rest
/// sampled.
fn copy_images<B: Backend>(
    rec: &mut B::Recording<'_>,
    pairs: &[(B::Texture, B::Texture)],
    extent: Extent,
) {
    if pairs.is_empty() {
        return;
    }
    let to: Vec<Barrier<B>> = pairs
        .iter()
        .flat_map(|&(src, dst)| {
            [
                Barrier::texture(src, Access::SAMPLED_READ, Access::COPY_READ),
                Barrier::discard(dst, Access::SAMPLED_READ, Access::COPY_WRITE),
            ]
        })
        .collect();
    rec.barrier(&to);
    let whole = Region::whole(extent);
    for &(src, dst) in pairs {
        rec.copy_texture(src, whole, dst, whole);
    }
    let back: Vec<Barrier<B>> = pairs
        .iter()
        .flat_map(|&(src, dst)| {
            [
                Barrier::texture(src, Access::COPY_READ, Access::SAMPLED_READ),
                Barrier::texture(dst, Access::COPY_WRITE, Access::SAMPLED_READ),
            ]
        })
        .collect();
    rec.barrier(&back);
}

/// A pass's target, the images it draws into and its depth.
type PassTarget<'a, B> = (
    &'a <B as Backend>::Target,
    &'a [<B as Backend>::Texture],
    <B as Backend>::Texture,
);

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

impl<B: Backend> PackGpu<B> {
    /// Writes the frame's uniform blocks and lightmap: the screen and the
    /// frame's counters, the world's uniforms when there is one, and the
    /// pack's own on top; `lightmap` is the frame's (`globals.rs`'s
    /// table: sky down, block across).
    pub(crate) fn prepare(
        &mut self,
        frame: &B::Frame<'_>,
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
        let frame_bytes = block.map(|mut block| {
            block.block_ids = own.block_table;
            block.options[0] = i32::from(own.options.on(PackOption::Unshaded));
            block.options[1] = i32::from(own.options.on(PackOption::SeparateAo));
            block.bytes()
        });
        let interface = &self.pack.interface;
        own.uniforms.write(frame, |pack_block, frame_block| {
            uniforms::fill(interface, pack_block, |name| {
                customs.get(name).or_else(|| values.get(name)).copied()
            });
            if let Some(bytes) = &frame_bytes {
                frame_block[..bytes.len()].copy_from_slice(bytes);
            }
        });
        // Once in a world: what the pack reads that Melon doesn't give
        // (or a custom uniform that didn't evaluate) reads zero.
        if world.is_some() && !own.options.on(PackOption::UnfilledLogged) {
            own.options.set(PackOption::UnfilledLogged, true);
            let unfilled = uniforms::unfilled(interface, |name| {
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
        let mut texels = own.lightmap_texels.write(frame);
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
        rec: &mut B::Recording<'_>,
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
        self.upload_lightmap(rec, slot);
        // The buffers cleared each frame: the images the frame draws first.
        let clears: Vec<(B::Texture, [f32; 4])> = sized
            .buffers
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let b = b.as_ref()?;
                let color = match b.format.clear? {
                    Clear::Color(color) => color,
                    Clear::Fog => fog,
                };
                Some((b.halves[start.newer(i.wrapping_as::<u32>())].texture, color))
            })
            .collect();
        clear_colors::<B>(rec, &clears, Access::SAMPLED_READ);
        clear_depths::<B>(rec, &[sized.depths[0].texture], Access::SAMPLED_READ);
        sized.images.begin_frame(rec, &self.pack);
        self.run(rec, &frame, 0..frame.at[0]);
        Some(frame)
    }

    /// After the shadow pass: the shadow colours' mips, then shadowcomp
    /// and prepare.
    pub(crate) fn after_shadow(&self, rec: &mut B::Recording<'_>, frame: &PackFrame) {
        self.settle_images(rec);
        self.shadow_mips(rec);
        self.run(rec, frame, frame.at[0]..frame.at[1]);
    }

    /// Iris's `ShadowRenderer.generateMipmaps`: the mipmapped shadow
    /// colours' mips, from what the shadow pass drew.
    fn shadow_mips(&self, rec: &mut B::Recording<'_>) {
        let Some(maps) = self.own.as_ref().and_then(|o| o.shadow_maps.as_ref()) else {
            return;
        };
        for (format, half) in maps.colors.iter().flatten() {
            if format.mipmapped {
                rec.generate_mips(half.texture, Access::SAMPLED_READ, Access::SAMPLED_READ);
            }
        }
    }

    /// After the gbuffers drawn before them: the depth without the
    /// translucent ones copied (`depthtex1`), then the deferred passes.
    pub(crate) fn after_opaque(&self, rec: &mut B::Recording<'_>, frame: &PackFrame) {
        self.settle_images(rec);
        self.copy_depth(rec, 0, 1);
        self.run(rec, frame, frame.at[1]..frame.at[2]);
    }

    /// The shadow pass's target, the images it draws into, its depth
    /// (`shadowtex0`) and size; `None` without shadow programs in the
    /// frame's dimension or a world's camera.
    pub(crate) fn shadow_target(&self, frame: &PackFrame) -> Option<(PassTarget<'_, B>, Extent)> {
        self.shadow.as_ref()?;
        let g = self.gbuffers()?;
        if g.programs_in(frame.d, gbuffers::SHADOW).is_empty() {
            return None;
        }
        let maps = self.own.as_ref()?.shadow_maps.as_ref()?;
        let target = self.sized.as_ref()?.gbuffers.shadow.as_ref()?;
        Some((
            (&target.target, &target.colors, maps.depths[0].texture),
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
    pub(crate) fn clear_shadow(&self, rec: &mut B::Recording<'_>) {
        let Some(maps) = self.own.as_ref().and_then(|o| o.shadow_maps.as_ref()) else {
            return;
        };
        let colors: Vec<(B::Texture, [f32; 4])> = maps
            .colors
            .iter()
            .flatten()
            .filter_map(|(format, half)| match format.clear? {
                Clear::Color(color) => Some((half.texture, color)),
                Clear::Fog => None,
            })
            .collect();
        clear_colors::<B>(rec, &colors, Access::SAMPLED_READ);
        clear_depths::<B>(rec, &[maps.depths[0].texture], Access::SAMPLED_READ);
    }

    /// `shadowtex0` into `shadowtex1`: the map without the translucent
    /// draws.
    pub(crate) fn copy_shadow_depth(&self, rec: &mut B::Recording<'_>) {
        if let Some(maps) = self.own.as_ref().and_then(|o| o.shadow_maps.as_ref()) {
            let pair = (maps.depths[0].texture, maps.depths[1].texture);
            copy_images::<B>(rec, &[pair], maps.extent);
        }
    }

    /// The passes after the gbuffers (composite, final); the next frame's
    /// start; the compose's set.
    pub(crate) fn end_frame(
        &self,
        rec: &mut B::Recording<'_>,
        frame: &PackFrame,
    ) -> Option<B::BindSet> {
        let (own, sized) = (self.own.as_ref()?, self.sized.as_ref()?);
        sized.images.settle(rec);
        self.run(
            rec,
            frame,
            frame.at[2]..self.pack.dimensions[frame.d].passes.len(),
        );
        let starts = own.plans[frame.d].1.len();
        self.start.set((frame.v + 1) % starts);
        Some(sized.compose[frame.d][frame.v].clone())
    }

    /// The whole frame with nothing drawn by gbuffers.
    #[cfg(test)]
    pub(crate) fn record(
        &self,
        rec: &mut B::Recording<'_>,
        slot: usize,
        fog: [f32; 4],
    ) -> Option<B::BindSet> {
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
    pub(crate) fn snapshot_copies(&self, phase: usize) -> Vec<(B::Texture, B::Texture)> {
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
    pub(crate) fn snapshot(&self, rec: &mut B::Recording<'_>, frame: &PackFrame, phase: usize) {
        let Some(sized) = self.sized.as_ref() else {
            return;
        };
        if let Some(copies) = sized.gbuffers.snapshots.get(&(frame.d, frame.v, phase)) {
            copy_images::<B>(rec, copies, sized.extent);
        }
    }

    /// The gbuffers pass `phase`'s target for `frame`, the images it draws
    /// into and its depth.
    pub(crate) fn gbuffers_target(
        &self,
        frame: &PackFrame,
        phase: usize,
    ) -> Option<PassTarget<'_, B>> {
        let sized = self.sized.as_ref()?;
        let target = sized.gbuffers.targets.get(&(frame.d, frame.v, phase))?;
        Some((&target.target, &target.colors, sized.depths[0].texture))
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
            crate::PackId::None
            | crate::PackId::Lit(_)
            | crate::PackId::BlockEntities
            | crate::PackId::Block { .. } => ids.entity(""),
        };
        let block_entity = match id {
            crate::PackId::Block { state, .. } => ids.block_entity(state),
            _ => ids.unnamed_block_entity(),
        };
        [entity, block_entity]
    }

    /// `currentRenderedItemId` of a draw of item `name` (empty: none),
    /// coded for the push ([`crate::pipeline::world::ITEM_STAGE_SHIFT`]):
    /// the pack's id (-1 unnamed) plus 2, 0 without an item.
    pub(crate) fn item_of(&self, name: &str) -> i32 {
        if name.is_empty() {
            return 0;
        }
        self.pack.ids.item(name).max(-1) + 2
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
            super::prelude::DrawKind,
            bool,
        ),
    ) -> Option<B::Pipeline> {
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
    pub(crate) fn sets_for(&self, pipeline: B::Pipeline) -> Option<[&B::BindSet; 2]> {
        let (d, v, phase, slot) = self.drawing.get()?;
        let own = self.own.as_ref()?;
        let program = own.gbuffers.as_ref()?.program_of(pipeline)?;
        let set = self
            .sized
            .as_ref()?
            .gbuffers
            .sets
            .get(&(program, d, v, phase))?;
        Some([set, own.uniforms.set(slot)])
    }

    /// Copies depth image `from` into `to` (`depthtex0` to `1` or `2`).
    pub(crate) fn copy_depth(&self, rec: &mut B::Recording<'_>, from: usize, to: usize) {
        let Some(sized) = self.sized.as_ref() else {
            return;
        };
        let pair = (sized.depths[from].texture, sized.depths[to].texture);
        copy_images::<B>(rec, &[pair], sized.extent);
    }

    /// The frame's lightmap texels (frame slot `slot`'s) into the lightmap.
    fn upload_lightmap(&self, rec: &mut B::Recording<'_>, slot: usize) {
        let Some(own) = self.own.as_ref() else {
            return;
        };
        let texture = own.lightmap.texture;
        let slot = Slot {
            index: slot.wrapping_as::<u32>(),
            count: own.slots,
        };
        rec.barrier(&[Barrier::discard(
            texture,
            Access::SAMPLED_READ,
            Access::COPY_WRITE,
        )]);
        rec.copy_buffer_to_texture(
            own.lightmap_texels.buffer(),
            own.lightmap_texels.offset(slot),
            texture,
            Region::whole(Extent::new(16, 16)),
        );
        rec.barrier(&[Barrier::texture(
            texture,
            Access::COPY_WRITE,
            Access::SAMPLED_READ,
        )]);
    }

    /// The pack's images written so far, seen by what runs next.
    fn settle_images(&self, rec: &mut B::Recording<'_>) {
        if let Some(sized) = self.sized.as_ref() {
            sized.images.settle(rec);
        }
    }

    /// Dimension `frame.d`'s full-screen passes `range`: a compute
    /// program dispatched, the others drawn.
    fn run(&self, rec: &mut B::Recording<'_>, frame: &PackFrame, range: std::ops::Range<usize>) {
        let (Some(own), Some(sized)) = (self.own.as_ref(), self.sized.as_ref()) else {
            return;
        };
        let (d, v) = (frame.d, frame.v);
        let (plan, _) = &own.plans[d];
        let dimension = &self.pack.dimensions[d];
        for i in range {
            let (phase, program) = dimension.passes[i];
            let (Some(set), Some(gpu)) = (&sized.passes[d][i][v], &own.programs[program]) else {
                continue;
            };
            let info = &self.pack.programs[program];
            if info.kind == melon_shaderpack::ir::Kind::Compute {
                let screen = (sized.extent.width, sized.extent.height);
                let groups = info.work_groups.map_or([1; 3], |g| g.count(screen));
                rec.bind_compute_pipeline(gpu.pipeline);
                rec.bind_sets(0, &[&set.set, own.uniforms.set(frame.slot)]);
                rec.dispatch(groups[0], groups[1], groups[2]);
                sized.images.settle(rec);
                continue;
            }
            let Some(target) = &set.target else {
                continue;
            };
            let before = plan.entering(frame.start, i);
            for &m in &info.mipmaps {
                if let Some(Some(b)) = sized.buffers.get(m as usize)
                    && b.format.mipmapped
                {
                    let texture = b.halves[before.newer(m)].texture;
                    rec.generate_mips(texture, Access::SAMPLED_READ, Access::SAMPLED_READ);
                }
            }
            let written: Vec<B::Texture> = if phase == Phase::Final {
                vec![sized.last.texture]
            } else {
                info.targets
                    .iter()
                    .filter_map(|&t| {
                        let b = sized.buffers[t as usize].as_ref()?;
                        Some(b.halves[before.older(t)].texture)
                    })
                    .collect()
            };
            let to: Vec<Barrier<B>> = written
                .iter()
                .map(|&t| Barrier::texture(t, Access::SAMPLED_READ, Access::COLOR_WRITE))
                .collect();
            rec.barrier(&to);
            let mut drawing = rec.begin_pass(target, &gbuffers::kept(written.len(), false));
            drawing.bind_pipeline(gpu.pipeline);
            drawing.bind_sets(0, &[&set.set, own.uniforms.set(frame.slot)]);
            drawing.draw(6, 1, 0, 0);
            drawing.end();
            let back: Vec<Barrier<B>> = written
                .iter()
                .map(|&t| Barrier::texture(t, Access::COLOR_WRITE, Access::SAMPLED_READ))
                .collect();
            rec.barrier(&back);
            sized.images.settle(rec);
        }
    }

    /// Every image to a defined start: the buffers to their clears (0
    /// without one), the depths to 1.
    fn init(&self, rec: &mut B::Recording<'_>) {
        let (Some(own), Some(sized)) = (self.own.as_ref(), self.sized.as_ref()) else {
            return;
        };
        let zero = [0.0; 4];
        let mut colors: Vec<(B::Texture, [f32; 4])> = sized
            .buffers
            .iter()
            .flatten()
            .flat_map(|b| {
                let color = match b.format.clear {
                    Some(Clear::Color(color)) => color,
                    _ => zero,
                };
                b.halves.iter().map(move |h| (h.texture, color))
            })
            .collect();
        colors.push((sized.last.texture, zero));
        colors.push((own.lightmap.texture, zero));
        let maps = own.shadow_maps.as_ref();
        colors.extend(
            maps.into_iter()
                .flat_map(|m| m.colors.iter().flatten())
                .map(|(_, half)| (half.texture, zero)),
        );
        clear_colors::<B>(rec, &colors, Access::NONE);
        let depths: Vec<B::Texture> = sized
            .depths
            .iter()
            .chain(maps.into_iter().flat_map(|m| &m.depths))
            .map(|d| d.texture)
            .chain([own.placeholders.depth.texture])
            .collect();
        clear_depths::<B>(rec, &depths, Access::NONE);
        sized.images.init(rec);
    }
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
