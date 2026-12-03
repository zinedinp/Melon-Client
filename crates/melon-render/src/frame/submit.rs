//! One frame on the GPU.

use crate::memory::mesh_arena::Uploads;
use crate::frame::world::WorldTarget;
use crate::memory::globals::Globals;
use crate::{Frame, FrameWaits, Renderer, VERTEX_CAPACITY};
use ash::vk;
use majestix_core::backend::{Barrier, Recording as RecordingOf};
use majestix_core::desc::Access;
use majestix_vk::{Frames, Presenter};
use melon_base::gfx::quad;
use miraculix::cast::Cast;
use numerobis::vulkan::swapchain::Extent;
use std::time::Instant;

impl<P: crate::OnVulkan> Renderer<P> {
    /// Where the last frame waited.
    pub fn last_waits(&self) -> FrameWaits {
        self.frames.last_waits
    }

    /// `GameRenderer.getAppliedPostEffects`: the post chains of the last
    /// frame that showed the world, the entity outline's not among them
    /// (vanilla runs that one apart from the requested effects).
    pub fn applied_post_effects(&self) -> &[String] {
        &self.frames.applied_post_effects
    }

    /// The GPU's frame and pass times, smoothed; `None` without timings.
    pub fn gpu_smoothed(&self) -> Option<(f32, &[(&'static str, f32)])> {
        let (total, passes) = self.gpu_timer.smoothed();
        (!passes.is_empty()).then_some((total, passes))
    }

    /// F3's GPU lines.
    pub fn gpu_profile(&self) -> Vec<String> {
        self.gpu_timer.lines()
    }

    /// The newest frame the GPU finished, unsmoothed.
    pub fn gpu_last_frame(&self) -> (f32, &[(&'static str, f32)]) {
        self.gpu_timer.last_frame()
    }

    /// The newest counted frame: how much each counted pass shaded, and how
    /// many frames were counted so far. Empty without `pipelineStatisticsQuery`
    /// or [`Self::count_shading`].
    pub fn gpu_last_stats(&self) -> (u64, &[(&'static str, crate::query::gpu_timer::PassStats)]) {
        self.gpu_timer.last_stats()
    }

    /// Counts the shading of every `every`th frame (pipeline statistics); 0 stops it.
    pub fn count_shading(&mut self, every: u32) {
        self.gpu_timer.count_every(every);
    }

    /// The staging and draw buffers this frame grows into, and the gathered
    /// draws copied in; once the frame slot is free.
    fn prepare_frame(&mut self, gpu_frame: &majestix_vk::Frame<'_>) -> anyhow::Result<()> {
        let current = self.frames.current;
        crate::texture_update::prepare(
            &mut self.memory.textures.update_staging,
            gpu_frame,
            &self.memory.textures.pending_inits,
            &self.memory.textures.pending_updates,
        )?;
        for arena in self.arenas().into_iter().flatten() {
            arena.prepare(gpu_frame)?;
        }
        if let Some(indirect) = &mut self.cull.indirect {
            let draws = indirect.gathered();
            indirect.prepare(gpu_frame, draws)?;
            indirect.upload(gpu_frame, self.cull.occlusion.is_some());
            if let Some(expand) = &mut self.cull.expand {
                let buffers = indirect.expand_buffers(current);
                expand.prepare(gpu_frame, buffers)?;
            }
            if let Some(occlusion) = &mut self.cull.occlusion
                && draws > 0
                && let Some(buffers) = indirect.culling_buffers(current)
            {
                occlusion.prepare(current, indirect.slots(), buffers)?;
            }
            if let Some(compact) = &mut self.memory.compact
                && indirect.sorted_compact()
            {
                let (quads, orders) = (&self.memory.translucent_quads, &self.memory.index_lists);
                compact.sync_pairs(indirect.sorted_runs().iter().filter_map(|run| {
                    quads
                        .block_buffer(run.vertices)
                        .zip(orders.block_buffer(run.indices))
                }))?;
            }
        }
        Ok(())
    }

    /// The mesh arenas, as the frame handles them alike.
    fn arenas(&mut self) -> [Option<&mut dyn Uploads<majestix_vk::Vulkan>>; 9] {
        let memory = &mut self.memory;
        [
            Some(&mut memory.meshes),
            Some(&mut memory.quad_meshes),
            Some(&mut memory.particle_meshes),
            Some(&mut memory.line_meshes),
            Some(&mut memory.index_lists),
            Some(&mut memory.translucent_quads),
            Some(&mut memory.quad_table),
            Some(&mut memory.sky_cube),
            memory.compact.as_mut().map(|c| c as &mut dyn Uploads<_>),
        ]
    }

    /// Records, submits and presents `frame`.
    ///
    /// # Errors
    ///
    /// When Vulkan fails or the device is lost.
    ///
    /// # Panics
    ///
    /// When called while a frame is recording (the ring and presenter are out).
    pub fn render(&mut self, frame: &Frame<'_>) -> anyhow::Result<()> {
        let mut ring = self
            .ring
            .take()
            .expect("the frame ring is back after each frame");
        let mut presenter = self
            .presenter
            .take()
            .expect("the presenter is back after each frame");
        let result = self.render_frame(&mut ring, &mut presenter, frame);
        self.ring = Some(ring);
        self.presenter = Some(presenter);
        result
    }

    fn render_frame(
        &mut self,
        ring: &mut Frames,
        presenter: &mut Presenter,
        frame: &Frame<'_>,
    ) -> anyhow::Result<()> {
        let calls = ui_calls(frame);
        let mut waits = FrameWaits::default();
        // What only reads the CPU's state, before waiting for the frame's slot.
        let started = Instant::now();
        self.gather_terrain(frame);
        waits.gather = started.elapsed();
        let started = Instant::now();
        // Waits for the slot's last frame and destroys what finished frames retired.
        let gpu_frame = ring.begin()?;
        let current = gpu_frame.slot().index() as usize;
        self.frames.current = current;
        waits.gpu = started.elapsed();
        // A capture this slot copied: its frame is done now.
        if let Some((_, readback)) = self.capture.pending.take_if(|(slot, _)| *slot == current) {
            self.finish_capture(&gpu_frame, readback);
        }
        #[cfg(feature = "hdr")]
        self.read_hdr10_plus(&gpu_frame, presenter);

        // Every allocation the frame needs, before an image is acquired: an
        // image acquired and then dropped costs the presenter a device wait.
        // Out of memory (another program holding the VRAM) just skips the frame.
        let started = Instant::now();
        self.prepare_frame(&gpu_frame)?;
        waits.prepare = started.elapsed();

        // Minimized: nothing to draw into, the frame is skipped.
        let Some(acquired) = self.acquire(presenter, &gpu_frame, &mut waits)? else {
            return Ok(());
        };
        let recording = Instant::now();

        self.ui_vertices.write(&gpu_frame, &frame.ui.vertices);
        let features = self.world_features();
        self.recording.features.set(features);
        self.write_uniforms(&gpu_frame, frame, features);

        let mut rec = gpu_frame.record()?;
        self.record_uploads(&gpu_frame, &mut rec, frame);
        let occluding = self.select_occlusion(&mut rec, frame, features);

        let index = acquired.index as usize;
        let main = self.swapchain.mains[index];
        self.record_scene_and_ui(
            &mut rec,
            frame,
            (main, index),
            (features, occluding),
            calls,
            &mut waits,
        );
        let readback = self.record_output(&mut rec, &gpu_frame, (index, acquired.image), main);
        if self.hdr.output.targets.is_none() {
            // The HDR output leaves the swapchain's image to be shown itself.
            let shown = Barrier::texture(main, Access::COLOR_WRITE, Access::PRESENT);
            RecordingOf::barrier(&mut rec, &[shown]);
        }
        self.gpu_timer.end(&mut rec, self.frames.current);
        let recorded = match rec.finish() {
            Ok(recorded) => recorded,
            Err(e) => {
                #[cfg(feature = "hdr")]
                self.drop_capture(readback);
                return Err(e.into());
            }
        };

        let submitting = Instant::now();
        let waits_on = [(
            acquired.wait,
            vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
        )];
        let submitted =
            gpu_frame.submit(&self.layer.queue, [recorded], &waits_on, &[acquired.signal]);
        if let Err(e) = submitted {
            #[cfg(feature = "hdr")]
            self.drop_capture(readback);
            return Err(e.into());
        }
        waits.submit = submitting.elapsed();
        waits.record =
            (submitting - recording).saturating_sub(waits.record_scene + waits.record_ui);
        for arena in self.arenas().into_iter().flatten() {
            arena.submitted();
        }
        if let Some(readback) = readback {
            // Read when the slot comes round again; `capturing` waits for
            // it before the next copy.
            self.capture.pending = Some((current, readback));
        }

        let started = Instant::now();
        // Out of date or resized: the next acquire makes a new swapchain.
        presenter.present(&self.layer.queue, acquired)?;
        waits.present = started.elapsed();
        self.frames.last_waits = waits;
        Ok(())
    }

    /// The terrain's draws for this frame, gathered from the meshes.
    fn gather_terrain(&mut self, frame: &Frame<'_>) {
        if let Some(indirect) = &mut self.cull.indirect {
            match frame.scene.and_then(|s| s.world.as_ref()) {
                Some(world) => {
                    let arenas = (
                        &self.memory.quad_meshes,
                        &self.memory.meshes,
                        &self.memory.index_lists,
                        &self.memory.translucent_quads,
                    );
                    indirect.gather(world, arenas);
                }
                None => indirect.clear(),
            }
        }
    }

    /// Whether the tone curve is HDR10+'s, counted from each frame.
    #[cfg(feature = "hdr")]
    fn dynamic_tone(&self) -> bool {
        use crate::hdr::output::ToneCurve;
        matches!(
            self.hdr.output.settings.tone,
            Some(ToneCurve::Hdr10Plus | ToneCurve::Hdr10PlusDisplay { .. })
        )
    }

    /// The HDR10+ curve from what this slot's last frame counted.
    #[cfg(feature = "hdr")]
    fn read_hdr10_plus(&mut self, gpu_frame: &majestix_vk::Frame<'_>, presenter: &mut Presenter) {
        use crate::hdr::output::ToneCurve;
        if self.dynamic_tone()
            && let Some(stats) = &mut self.hdr.stats
        {
            let target = self.hdr.output.settings.peak;
            if let Some(mut curve) = stats.read(gpu_frame, target) {
                // HDR10+'s first application version, as its displays take it.
                curve.application_version = 1;
                let to_display = matches!(
                    self.hdr.output.settings.tone,
                    Some(ToneCurve::Hdr10PlusDisplay { .. })
                ) && presenter.set_hdr10_plus(&curve.to_t35());
                self.hdr.output.dynamic = (!to_display).then_some(curve);
            }
        }
    }

    /// The next swapchain image, its targets rebuilt when the swapchain is
    /// new; `None` while minimized.
    fn acquire(
        &mut self,
        presenter: &mut Presenter,
        gpu_frame: &majestix_vk::Frame<'_>,
        waits: &mut FrameWaits,
    ) -> anyhow::Result<Option<majestix_vk::Acquired>> {
        let started = Instant::now();
        let window = Extent::new(self.swapchain.window.width, self.swapchain.window.height);
        let Some(acquired) = presenter.acquire(gpu_frame, window)? else {
            return Ok(None);
        };
        waits.acquire = started.elapsed();
        let fresh = presenter.images().len() != self.swapchain.images.len()
            || presenter
                .images()
                .iter()
                .zip(&self.swapchain.images)
                .any(|(new, old)| new != old);
        if fresh || self.swapchain.targets.is_empty() {
            // A new swapchain (or a rebuild that failed half-way).
            self.rebuild_targets(presenter)?;
        }
        Ok(Some(acquired))
    }

    /// The world into `main` (swapchain image `index`), then the UI over it,
    /// the menu blur and the UI's own layer.
    fn record_scene_and_ui(
        &mut self,
        rec: &mut majestix_vk::Recording<'_>,
        frame: &Frame<'_>,
        (main, index): (majestix_vk::Texture, usize),
        (features, occluding): (crate::frame::world::WorldFeatures, bool),
        calls: &[quad::DrawCall],
        waits: &mut FrameWaits,
    ) {
        let chains = self.world_chains(frame, features);
        let full_scissor = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: self.swapchain.extent,
        };
        let blur = frame
            .blur
            .filter(|blur| blur.radius > 0.0)
            .filter(|_| self.prepare_blur());
        let layered = self.hdr.output.targets.is_some();
        let (early, late) = split_ui(calls, blur.map(|blur| blur.ui_split), layered);

        let target = WorldTarget {
            main,
            index,
            depth: self.swapchain.depth,
        };
        let mut scene_pass = self.record_world(
            rec,
            frame,
            &target,
            (&chains, occluding),
            &mut waits.record_scene,
        );
        self.gpu_timer.counted_pass(scene_pass.in_pass(), "ui");
        let started = Instant::now();
        self.record_ui(scene_pass.in_pass(), frame, early, full_scissor);
        waits.record_ui = started.elapsed();
        self.gpu_timer.mark(scene_pass.in_pass(), "ui");

        scene_pass.end();
        if let Some(blur) = blur {
            self.record_blur(
                &mut scene_pass,
                main,
                blur.radius,
                frame,
                if layered { &[] } else { late },
            );
        }
        let _ = scene_pass.finish();
        if layered {
            self.record_ui_layer(rec, frame, late);
        }
    }

    /// The HDR output pass into swapchain image `image`, and a screenshot's
    /// copy when one is wanted.
    fn record_output(
        &mut self,
        rec: &mut majestix_vk::Recording<'_>,
        gpu_frame: &majestix_vk::Frame<'_>,
        image: (usize, majestix_vk::Image),
        main: majestix_vk::Texture,
    ) -> Option<crate::frame::capture::Readback> {
        let layered = self.hdr.output.targets.is_some();
        let capture = self.capturing();
        let readback = if capture && !layered {
            self.record_capture(rec, gpu_frame.slot(), main)
        } else {
            None
        };
        if layered {
            self.gpu_timer.pass(rec, "output");
            self.hdr.output.record(
                rec,
                image,
                self.swapchain.extent,
                vk::ImageLayout::PRESENT_SRC_KHR,
            );
            self.gpu_timer.mark(rec, "output");
        }
        #[cfg(feature = "hdr")]
        if self.dynamic_tone()
            && let (Some(stats), Some(targets)) = (&self.hdr.stats, &self.hdr.output.targets)
        {
            stats.record(
                rec,
                gpu_frame,
                targets.scene,
                self.swapchain.extent,
                self.hdr.output.settings.paper_white.nearest_as::<f32>(),
            );
        }
        if layered && capture {
            self.record_output_capture(rec, gpu_frame.slot(), main)
        } else {
            readback
        }
    }

    /// The globals, the UI's uniforms and what a shader pack reads this frame.
    fn write_uniforms(
        &mut self,
        gpu_frame: &majestix_vk::Frame<'_>,
        frame: &Frame<'_>,
        features: crate::frame::world::WorldFeatures,
    ) {
        let world = frame.scene.and_then(|scene| scene.world.as_ref());
        let mut globals = world.map_or_else(Globals::plain, |world| {
            Globals::for_world(world, self.aspect_ratio())
        });
        if features.on(crate::frame::world::WorldFeature::LightGains)
            && self.hdr.surface_info.hdr_scene
            && let Some(world) = world
        {
            globals.with_gains(&self.light_gains, &world.lightmap);
        }
        globals.screen = [
            self.swapchain.extent.width.max(1).nearest_as::<f32>(),
            self.swapchain.extent.height.max(1).nearest_as::<f32>(),
            0.0,
            0.0,
        ];
        self.memory.globals.write(gpu_frame, &globals);
        self.gui_uniforms
            .write(gpu_frame, &self.gui_frame(frame.ui_size, world));
        if let Some(scene) = frame.scene {
            self.prepare_pack_outline(gpu_frame, scene);
        }
        let aspect = self.aspect_ratio();
        if self
            .pack
            .as_ref()
            .is_some_and(crate::pack::PackGpu::draws_world)
        {
            // A pack's model prelude reads the vertex meshes through set 4.
            let meshes = self.memory.meshes.handles();
            if let Err(e) = self.memory.quad_sets.sync(meshes) {
                melon_base::warn!("Shader pack: vertex mesh sets: {e:#}");
            }
        }
        if let Some(pack) = self.pack.as_mut().filter(|p| p.draws_world()) {
            pack.prepare(gpu_frame, world, (aspect, &globals.lightmap));
        }
    }

    /// The frame's uploads, pictures and the terrain's expansion, first in `rec`.
    fn record_uploads(
        &mut self,
        gpu_frame: &majestix_vk::Frame<'_>,
        rec: &mut majestix_vk::Recording<'_>,
        frame: &Frame<'_>,
    ) {
        self.gpu_timer.begin(rec, self.frames.current);
        self.gpu_timer.pass(rec, "upload");
        let inits = std::mem::take(&mut self.memory.textures.pending_inits);
        self.memory.textures.pending_init_bytes = 0;
        let updates = std::mem::take(&mut self.memory.textures.pending_updates);
        crate::texture_update::record(
            &self.layer.device,
            &mut self.memory.textures.update_staging,
            gpu_frame,
            rec,
            &inits,
            &updates,
        );
        crate::memory::mesh_arena::record_all(gpu_frame, rec, &mut self.arenas());

        self.gpu_timer.mark(rec, "upload");
        self.record_pictures(rec, frame.pictures);
        if let (Some(expand), Some(indirect)) = (&self.cull.expand, &self.cull.indirect) {
            let (entries, eye) = indirect.expanding();
            let bounds = self.cull.occlusion.is_some();
            if entries > 0 {
                self.gpu_timer.pass(rec, "expand");
            }
            expand.record(gpu_frame, rec, (entries, eye, bounds));
            if entries > 0 {
                self.gpu_timer.mark(rec, "expand");
            }
        }
    }

    /// The terrain's occlusion culling: phase 1 picked before the scene's
    /// pass; whether it culls this frame.
    fn select_occlusion(
        &mut self,
        rec: &mut majestix_vk::Recording<'_>,
        frame: &Frame<'_>,
        features: crate::frame::world::WorldFeatures,
    ) -> bool {
        let (draws, runs) = self
            .cull
            .indirect
            .as_ref()
            .map_or((0, 0), |i| (i.gathered(), i.run_count()));
        let occluding = features.on(crate::frame::world::WorldFeature::Occlusion)
            && draws > 0
            && frame.scene.is_some_and(|scene| scene.world.is_some())
            && self
                .cull
                .occlusion
                .as_ref()
                .is_some_and(|o| o.ready(self.frames.current));
        self.recording.occluding.set(occluding);
        if occluding && let Some(occlusion) = &mut self.cull.occlusion {
            self.gpu_timer.pass(rec, "occlusion");
            occlusion.record_select(rec, self.frames.current, (draws, runs));
            self.gpu_timer.mark(rec, "occlusion");
        }
        occluding
    }

    /// A screenshot of the HDR output: the frame as the display gets it (HDR
    /// outputs), coded while the scene image and UI layer are still sampled;
    /// then the SDR image, the UI layer laid over the scene image.
    fn record_output_capture(
        &mut self,
        rec: &mut majestix_vk::Recording<'_>,
        slot: majestix_vk::Slot,
        main: majestix_vk::Texture,
    ) -> Option<crate::frame::capture::Readback> {
        #[cfg(feature = "hdr")]
        let hdr_shot = self
            .hdr
            .output
            .record_hdr_shot(rec, self.swapchain.extent)
            .unwrap_or_else(|e| {
                melon_base::warn!("renderer: no HDR screenshot: {e:#}");
                None
            });
        if !self.hdr.output.record_sdr(rec, self.swapchain.extent) {
            self.hdr.output.record_merge(rec, self.swapchain.extent);
        }
        let readback = self.record_capture(rec, slot, main);
        #[cfg(feature = "hdr")]
        let readback = match (readback, hdr_shot) {
            (Some(readback), Some(hdr)) => Some(self.record_hdr_capture(rec, slot, readback, hdr)),
            (readback, hdr) => {
                if let Some(hdr) = hdr {
                    self.hdr.output.retire_shot(hdr);
                }
                readback
            }
        };
        readback
    }
}

/// The UI's calls whose vertices fit the buffer; past it, a warning once.
fn ui_calls<'f>(frame: &'f Frame<'_>) -> &'f [quad::DrawCall] {
    let ui_vertices = frame.ui.vertices.len().min(VERTEX_CAPACITY);
    if ui_vertices < frame.ui.vertices.len() {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            melon_base::warn!(
                "UI vertex buffer full ({} > {VERTEX_CAPACITY}): the rest is not drawn",
                frame.ui.vertices.len()
            );
        });
    }
    fitting(&frame.ui.calls, ui_vertices)
}

/// The UI drawn in the scene's pass, and the rest. With the menu blur
/// (`blur_split`), the UI over the blur; with the HDR output (`layered`),
/// the UI after the last call that reads the scene under it (the
/// crosshair's invert, the vignette) goes into a layer of its own, which the
/// output pass lays over the scene at the UI's brightness.
fn split_ui(
    calls: &[quad::DrawCall],
    blur_split: Option<usize>,
    layered: bool,
) -> (&[quad::DrawCall], &[quad::DrawCall]) {
    match blur_split {
        Some(split) => calls.split_at(split.min(calls.len())),
        None if layered => {
            let reads_scene = |c: &quad::DrawCall| {
                matches!(c.blend, quad::BlendMode::Invert | quad::BlendMode::Vignette)
            };
            calls.split_at(calls.iter().rposition(reads_scene).map_or(0, |i| i + 1))
        }
        None => (calls, &[][..]),
    }
}

// The leading calls whose vertices all fit in the first `vertices`.
fn fitting(calls: &[quad::DrawCall], vertices: usize) -> &[quad::DrawCall] {
    &calls[..calls.partition_point(|c| (c.first + c.count) as usize / 6 * 4 <= vertices)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_base::gfx::TextureId;

    fn call(first: u32, count: u32) -> quad::DrawCall {
        quad::DrawCall {
            texture: TextureId(0),
            first,
            count,
            scissor: None,
            blend: quad::BlendMode::Alpha,
            program: quad::Program::Sprite,
        }
    }

    #[test]
    fn calls_past_the_buffer_are_dropped_whole() {
        let calls = [call(0, 6), call(6, 6), call(12, 6)];
        assert_eq!(fitting(&calls, 12).len(), 3);
        assert_eq!(fitting(&calls, 11).len(), 2);
        assert_eq!(fitting(&calls, 3).len(), 0);
    }
}
