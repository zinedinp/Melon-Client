//! One frame on the GPU.

use crate::frame::capture::ReadbackOf;
use crate::frame::world::WorldTarget;
use crate::memory::globals::Globals;
use crate::output::Output as _;
use crate::query::Timer as _;
use crate::{Frame, FrameWaits, Renderer, VERTEX_CAPACITY};
use anyhow::Context as _;
use majestix_core::backend::{
    Acquired as _, Backend, Barrier, Frame as FrameOf, Frames as _, Presenter as PresenterOf,
    Recording as RecordingOf,
};
use majestix_core::desc::Access;
use melon_base::gfx::uploads::{Uploads, record_all};
use melon_base::gfx::{quad, ui};
use miraculix::cast::Cast;
use std::time::Instant;

impl<P: crate::Platform> Renderer<P> {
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
    pub fn gpu_last_stats(&self) -> (u64, &[(&'static str, crate::query::PassStats)]) {
        self.gpu_timer.last_stats()
    }

    /// Counts the shading of every `every`th frame (pipeline statistics); 0 stops it.
    pub fn count_shading(&mut self, every: u32) {
        self.gpu_timer.count_every(every);
    }

    /// The staging and draw buffers this frame grows into, and the gathered
    /// draws copied in; once the frame slot is free.
    fn prepare_frame(&mut self, gpu_frame: &crate::GpuFrameOf<'_, P>) -> anyhow::Result<()> {
        let current = self.frames.current;
        melon_base::gfx::texture_update::prepare(
            &mut self.memory.textures.update_staging,
            gpu_frame,
            &self.memory.textures.pending_inits,
            &self.memory.textures.pending_updates,
        )
        .context("texture uploads")?;
        for arena in self.arenas().into_iter().flatten() {
            arena.prepare(gpu_frame).context("mesh uploads")?;
        }
        if let Some(indirect) = &mut self.cull.indirect {
            let draws = indirect.gathered();
            indirect
                .prepare(gpu_frame, draws)
                .context("terrain draw lists")?;
            indirect.upload(gpu_frame, self.cull.occlusion.is_some());
            if let Some(expand) = &mut self.cull.expand {
                let buffers = indirect.expand_buffers(current);
                expand
                    .prepare(gpu_frame, buffers)
                    .context("terrain expansion")?;
            }
            if let Some(occlusion) = &mut self.cull.occlusion
                && draws > 0
                && let Some(buffers) = indirect.culling_buffers(current)
            {
                occlusion
                    .prepare(current, indirect.slots(), buffers)
                    .context("occlusion culling")?;
            }
            if let Some(compact) = &mut self.memory.compact
                && indirect.sorted_compact()
            {
                let (quads, orders) = (&self.memory.translucent_quads, &self.memory.index_lists);
                compact
                    .sync_pairs(indirect.sorted_runs().iter().filter_map(|run| {
                        quads
                            .block_buffer(run.vertices)
                            .zip(orders.block_buffer(run.indices))
                    }))
                    .context("translucent tables")?;
            }
        }
        Ok(())
    }

    /// The mesh arenas and the UI's indices, as the frame handles them alike.
    fn arenas(&mut self) -> [Option<&mut dyn Uploads<crate::Be<P>>>; 10] {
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
            Some(&mut self.ui_vertices),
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
        self.trim_if_short();
        self.sample_depth_for_oit(frame);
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
        if result.as_ref().is_err_and(|e| P::out_of_memory(e)) {
            melon_base::gfx::pressure::report();
        }
        result
    }

    fn render_frame(
        &mut self,
        ring: &mut <crate::Be<P> as majestix_core::backend::Backend>::Frames,
        presenter: &mut <crate::Be<P> as majestix_core::backend::Backend>::Presenter,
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
        let current = gpu_frame.slot().index as usize;
        self.frames.current = current;
        waits.gpu = started.elapsed();
        // A capture this slot copied: its frame is done now.
        if let Some((_, readback)) = self.capture.pending.take_if(|(slot, _)| *slot == current) {
            self.finish_capture(&gpu_frame, readback);
        }
        self.output.begin_frame(&gpu_frame, presenter);

        // Every allocation the frame needs, before an image is acquired: an
        // image acquired and then dropped costs the presenter a device wait.
        // Out of memory (another program holding the VRAM) just skips the frame.
        let started = Instant::now();
        self.prepare_frame(&gpu_frame)?;
        waits.prepare = started.elapsed();

        // Minimized: nothing to draw into, the frame is skipped.
        let Some(acquired) = self.acquire(presenter, &gpu_frame, &mut waits)? else {
            self.frames.hidden = self.frames.hidden.saturating_add(1);
            return Ok(());
        };
        self.frames.hidden = 0;
        let recording = Instant::now();
        // The frame's own targets, at the size `acquire` settled on: the
        // uniforms say which the terrain reads.
        // Whether the world goes into the anti-aliasing's image, which may
        // be of another size.
        self.begin_aa(frame);
        self.prepare_inputs(frame);
        self.prepare_oit(frame);

        self.ui_vertices.write(&gpu_frame, &frame.ui.vertices);
        let features = self.world_features();
        self.recording.features.set(features);
        self.write_uniforms(&gpu_frame, frame, features);

        let mut rec = gpu_frame.record()?;
        self.record_uploads(&gpu_frame, &mut rec, frame);
        let occluding = self.select_occlusion(&mut rec, frame, features);

        let index = acquired.index() as usize;
        let main = self.swapchain.mains[index];
        self.record_scene_and_ui(
            &mut rec,
            frame,
            (main, index),
            (features, occluding),
            calls,
            &mut waits,
        );
        let readback = self.record_output(&mut rec, &gpu_frame, index, main);
        if self.swapchain.ui_layer.is_none() {
            // An output pass leaves the swapchain's image to be shown itself.
            let shown = Barrier::texture(main, Access::COLOR_WRITE, Access::PRESENT);
            RecordingOf::barrier(&mut rec, &[shown]);
        }
        self.gpu_timer.end(&mut rec, self.frames.current);
        // A capture cut short retires its HDR shot as it drops.
        let recorded = rec.finish()?;
        let submitting = Instant::now();
        PresenterOf::submit(presenter, gpu_frame, recorded, &acquired)?;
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
        presenter.show(acquired)?;
        waits.present = started.elapsed();
        self.frames.last_waits = waits;
        Ok(())
    }

    /// The terrain's draws for this frame, gathered from the meshes.
    fn gather_terrain(&mut self, frame: &Frame<'_>) {
        if let Some(indirect) = &mut self.cull.indirect {
            let scene = frame.scene;
            match scene.and_then(|s| s.world.as_ref()) {
                Some(world) => {
                    let arenas = (
                        &self.memory.quad_meshes,
                        &self.memory.meshes,
                        &self.memory.index_lists,
                        &self.memory.translucent_quads,
                    );
                    let shadow = scene.and_then(|s| s.shadow.as_ref());
                    indirect.gather((world, shadow), arenas);
                }
                None => indirect.clear(),
            }
        }
    }

    /// The next swapchain image, its targets rebuilt when the swapchain is
    /// new; `None` while minimized.
    fn acquire(
        &mut self,
        presenter: &mut <crate::Be<P> as majestix_core::backend::Backend>::Presenter,
        gpu_frame: &crate::GpuFrameOf<'_, P>,
        waits: &mut FrameWaits,
    ) -> anyhow::Result<Option<<P::B as Backend>::Acquired>> {
        let started = Instant::now();
        let window = self.swapchain.window;
        let Some(acquired) = PresenterOf::acquire(presenter, gpu_frame, window)? else {
            return Ok(None);
        };
        waits.acquire = started.elapsed();
        // A new swapchain's images are all new.
        let known = self.swapchain.images.get(acquired.index() as usize);
        if known != Some(&acquired.texture()) {
            // Or a rebuild that failed half-way, which leaves none.
            self.rebuild_targets(presenter)
                .context("the window's render targets")?;
        }
        Ok(Some(acquired))
    }

    /// The world into `main` (swapchain image `index`), then the UI over it,
    /// the menu blur and the UI's own layer.
    fn record_scene_and_ui(
        &mut self,
        rec: &mut crate::RecOf<'_, P>,
        frame: &Frame<'_>,
        (main, index): (crate::TexOf<P>, usize),
        (features, occluding): (crate::frame::world::WorldFeatures, bool),
        calls: &[quad::DrawCall],
        waits: &mut FrameWaits,
    ) {
        let chains = self.world_chains(frame, features);
        let pack_blur = self.has_pack_blur();
        let blur = frame
            .blur
            .filter(|blur| blur.radius > 0.0)
            .filter(|_| pack_blur || self.prepare_blur());
        let layered = self.swapchain.ui_layer.is_some();
        let (early, late) = split_ui(calls, blur.map(|blur| blur.ui_split), layered);

        // Post chains copy the scene's image, which a multisampled one
        // can't be: such a frame is drawn as it is without anti-aliasing.
        // Its size and the depth buffer everything reads are the window's
        // either way.
        if self.aa.multisampled() && !chains.names.is_empty() {
            self.recording.aa.set(false);
        }
        let aa = self.recording.aa.get();
        let target = WorldTarget {
            main: self.aa.scene().filter(|_| aa).map_or(main, |s| s.texture),
            index,
            depth: self.scene_pass_depth(),
        };
        let mut scene_pass = self.record_world(
            rec,
            frame,
            &target,
            (&chains, occluding),
            &mut waits.record_scene,
        );
        if aa {
            scene_pass = self.record_aa(scene_pass, (main, index), frame);
        }
        self.gpu_timer.counted_pass(scene_pass.in_pass(), "ui");
        let started = Instant::now();
        self.record_ui(scene_pass.in_pass(), frame, early);
        waits.record_ui = started.elapsed();
        self.gpu_timer.mark_in(scene_pass.in_pass(), "ui");

        scene_pass.end();
        if let Some(blur) = blur {
            let late = if layered { &[] } else { late };
            if pack_blur {
                self.record_pack_blur(&mut scene_pass, main, frame, late);
            } else {
                self.record_blur(&mut scene_pass, main, blur.radius, frame, late);
            }
        }
        let _ = scene_pass.finish();
        if layered {
            self.record_ui_layer(rec, frame, late);
        }
    }

    /// The output pass into swapchain image `index`, and a screenshot's
    /// copy when one is wanted.
    fn record_output(
        &mut self,
        rec: &mut crate::RecOf<'_, P>,
        gpu_frame: &crate::GpuFrameOf<'_, P>,
        index: usize,
        main: crate::TexOf<P>,
    ) -> Option<ReadbackOf<P>> {
        let capture = self.capturing();
        let slot = FrameOf::slot(gpu_frame);
        if self.swapchain.ui_layer.is_none() {
            return if capture {
                self.record_capture(rec, slot, main)
            } else {
                None
            };
        }
        self.gpu_timer.pass(rec, "output");
        self.output.record(rec, gpu_frame, index);
        self.gpu_timer.mark(rec, "output");
        if capture {
            self.record_output_capture(rec, slot, main)
        } else {
            None
        }
    }

    /// The globals, the UI's uniforms and what a shader pack reads this frame.
    fn write_uniforms(
        &mut self,
        gpu_frame: &crate::GpuFrameOf<'_, P>,
        frame: &Frame<'_>,
        features: crate::frame::world::WorldFeatures,
    ) {
        let world = frame.scene.and_then(|scene| scene.world.as_ref());
        let mut globals = world.map_or_else(Globals::plain, |world| {
            Globals::for_world(world, self.aspect_ratio())
        });
        if features.on(crate::frame::world::WorldFeature::LightGains)
            && self.output.surface_info().hdr_scene
            && let Some(world) = world
        {
            globals.with_gains(&self.light_gains, &world.lightmap);
        }
        let drawn = self.world_extent();
        let (width, height) = (
            drawn.width.max(1).nearest_as::<f32>(),
            drawn.height.max(1).nearest_as::<f32>(),
        );
        globals.screen = [
            width,
            height,
            crate::pass::inputs::shader_bits(self.inputs.terrain_reads()),
            // Lines keep their width in pixels as shown.
            width / self.swapchain.extent.width.max(1).nearest_as::<f32>() - 1.0,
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
            let owner = crate::memory::quad_table::Owner::Vertices;
            if let Err(e) = self.memory.quad_sets.sync(owner, meshes) {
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
        gpu_frame: &crate::GpuFrameOf<'_, P>,
        rec: &mut crate::RecOf<'_, P>,
        frame: &Frame<'_>,
    ) {
        self.gpu_timer.begin(rec, self.frames.current);
        self.gpu_timer.pass(rec, "upload");
        let inits = std::mem::take(&mut self.memory.textures.pending_inits);
        self.memory.textures.pending_init_bytes = 0;
        let updates = std::mem::take(&mut self.memory.textures.pending_updates);
        melon_base::gfx::texture_update::record(
            &*self.device,
            &mut self.memory.textures.update_staging,
            gpu_frame,
            rec,
            &inits,
            &updates,
        );
        record_all(gpu_frame, rec, &mut self.arenas());

        self.gpu_timer.mark(rec, "upload");
        self.record_pictures(rec, frame.pictures);
        if let Some(indirect) = &self.cull.indirect {
            indirect.record_uploads(self.frames.current, rec);
        }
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
        rec: &mut crate::RecOf<'_, P>,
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

    /// A screenshot through the output pass: the frame as the display gets
    /// it (HDR outputs), coded while the layers are still sampled; then the
    /// SDR image, the UI layer laid over the scene layer.
    fn record_output_capture(
        &mut self,
        rec: &mut crate::RecOf<'_, P>,
        slot: majestix_core::backend::Slot,
        main: crate::TexOf<P>,
    ) -> Option<ReadbackOf<P>> {
        // A shot not copied retires as it drops.
        let hdr_shot = self.output.record_shots(rec);
        let readback = self.record_capture(rec, slot, main);
        #[cfg(feature = "hdr")]
        let readback = match (readback, hdr_shot) {
            (Some(readback), Some(taken)) => {
                Some(self.record_hdr_capture(rec, slot, readback, taken))
            }
            (readback, _) => readback,
        };
        #[cfg(not(feature = "hdr"))]
        drop(hdr_shot);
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
    ui::fitting(&frame.ui.calls, ui_vertices)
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
