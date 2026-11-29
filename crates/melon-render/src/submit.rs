//! One frame on the GPU.

use super::globals::Globals;
use super::record::scene::ScenePart;
use super::{Frame, FrameWaits, Renderer, VERTEX_CAPACITY};
use ash::vk;
use melon_base::gfx::vk_util::PassStart;
use super::scene_pass::ScenePass;
use majestix_vk::{Frames, Presenter};
use melon_base::gfx::quad;
use numerobis::vulkan::swapchain::Extent;
use std::time::Instant;

impl Renderer {
    pub fn render(&mut self, frame: &Frame<'_>) -> anyhow::Result<()> {
        // SAFETY: the renderer owns its device and frames, and `&mut self` keeps recording on one thread.
        unsafe { self.render_inner(frame) }
    }

    /// Whether the device does the terrain's multi-draws.
    pub fn multi_draws(&self) -> bool {
        self.indirect.is_some()
    }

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
    pub fn gpu_last_stats(&self) -> (u64, &[(&'static str, super::gpu_timer::PassStats)]) {
        self.gpu_timer.last_stats()
    }

    /// Counts the shading of every `every`th frame (pipeline statistics); 0 stops it.
    pub fn count_shading(&mut self, every: u32) {
        self.gpu_timer.count_every(every);
    }

    /// The staging and draw buffers this frame grows into, and the gathered
    /// draws copied in; once the frame slot is free.
    unsafe fn prepare_frame(&mut self, gpu_frame: &majestix_vk::Frame<'_>) -> anyhow::Result<()> {
        let current = self.frames.current;
        super::texture_update::prepare(
            &mut self.textures.update_staging,
            gpu_frame,
            &self.textures.pending_inits,
            &self.textures.pending_updates,
        )?;
        for arena in self.arenas() {
            arena.prepare(gpu_frame)?;
        }
        if let Some(indirect) = &mut self.indirect {
            let draws = indirect.gathered();
            indirect.prepare(gpu_frame, draws)?;
            indirect.upload(gpu_frame, self.occlusion.is_some());
            if let Some(expand) = &mut self.expand {
                let buffers = indirect.expand_buffers(current);
                expand.prepare(gpu_frame, buffers)?;
            }
            if let Some(occlusion) = &mut self.occlusion
                && draws > 0
            {
                let buffers = indirect.culling_buffers(current);
                let slots = indirect.slots();
                // SAFETY: `device` is live, and the infos name only its own live handles.
                unsafe {
                    occlusion.prepare(&self.device, &self.mem_props, current, slots, buffers)
                }?;
            }
        }
        Ok(())
    }

    /// The mesh arenas, as the frame handles them alike.
    fn arenas(&mut self) -> [&mut dyn super::mesh_arena::Uploads; 5] {
        [
            &mut self.meshes,
            &mut self.quad_meshes,
            &mut self.particle_meshes,
            &mut self.line_meshes,
            &mut self.index_lists,
        ]
    }

    pub(super) unsafe fn render_inner(&mut self, frame: &Frame<'_>) -> anyhow::Result<()> {
        let mut ring = self
            .ring
            .take()
            .expect("the frame ring is back after each frame");
        let mut presenter = self
            .presenter
            .take()
            .expect("the presenter is back after each frame");
        // SAFETY: the caller's promise, passed on.
        let result = unsafe { self.render_frame(&mut ring, &mut presenter, frame) };
        self.ring = Some(ring);
        self.presenter = Some(presenter);
        result
    }

    unsafe fn render_frame(
        &mut self,
        ring: &mut Frames,
        presenter: &mut Presenter,
        frame: &Frame<'_>,
    ) -> anyhow::Result<()> {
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
        let calls = fitting(&frame.ui.calls, ui_vertices);
        let mut waits = FrameWaits::default();
        // What only reads the CPU's state, before waiting for the frame's slot.
        let started = Instant::now();
        if let Some(indirect) = &mut self.indirect {
            match frame.scene.and_then(|s| s.world.as_ref()) {
                Some(world) => {
                    let arenas = (&self.quad_meshes, &self.meshes, &self.index_lists);
                    indirect.gather(world, arenas);
                }
                None => indirect.clear(),
            }
        }
        waits.gather = started.elapsed();
        let started = Instant::now();
        // Waits for the slot's last frame and destroys what finished frames retired.
        let gpu_frame = ring.begin()?;
        let current = gpu_frame.slot().index() as usize;
        self.frames.current = current;
        waits.gpu = started.elapsed();
        // A capture this slot copied: its frame is done now.
        if let Some((_, readback)) = self
            .capture
            .pending
            .take_if(|(slot, _)| *slot == current)
        {
            self.finish_capture(&gpu_frame, readback);
        }
        // The HDR10+ curve from what this slot's last frame counted.
        #[cfg(feature = "hdr")]
        let dynamic = matches!(
            self.output.settings.tone,
            Some(super::output::ToneCurve::Hdr10Plus | super::output::ToneCurve::Hdr10PlusDisplay { .. })
        );
        #[cfg(feature = "hdr")]
        if dynamic && let Some(stats) = &mut self.hdr_stats {
            let target = self.output.settings.peak;
            if let Some(mut curve) = stats.read(&gpu_frame, target) {
                // HDR10+'s first application version, as its displays take it.
                curve.application_version = 1;
                let to_display = matches!(
                    self.output.settings.tone,
                    Some(super::output::ToneCurve::Hdr10PlusDisplay { .. })
                ) && presenter.set_hdr10_plus(&curve.to_t35());
                self.output.dynamic = (!to_display).then_some(curve);
            }
        }

        // Every allocation the frame needs, before an image is acquired: an
        // image acquired and then dropped costs the presenter a device wait.
        // Out of memory (another program holding the VRAM) just skips the frame.
        let started = Instant::now();
        // SAFETY: `device` is live, and the infos name only its own live handles.
        unsafe { self.prepare_frame(&gpu_frame) }?;
        waits.prepare = started.elapsed();

        let started = Instant::now();
        let window = Extent::new(self.swapchain.window.width, self.swapchain.window.height);
        // Minimized: nothing to draw into, the frame is skipped.
        let Some(acquired) = presenter.acquire(&gpu_frame, window)? else {
            return Ok(());
        };
        waits.acquire = started.elapsed();
        let fresh = presenter.images().len() != self.swapchain.images.len()
            || presenter
                .images()
                .iter()
                .zip(&self.swapchain.images)
                .any(|(new, &old)| new.raw() != old);
        if fresh || self.swapchain.targets.is_empty() {
            // A new swapchain (or a rebuild that failed half-way).
            // SAFETY: `device` is live, and the infos name only its own live handles.
            unsafe { self.rebuild_targets(presenter) }?;
        }
        let image_index = acquired.index;
        let recording = Instant::now();

        self.ui_vertices.write(&gpu_frame, &frame.ui.vertices);

        let mut globals = frame
            .scene
            .and_then(|scene| scene.world.as_ref())
            .map_or_else(Globals::plain, |world| {
                Globals::for_world(world, self.aspect_ratio())
            });
        if self.surface_info.hdr_scene
            && let Some(world) = frame.scene.and_then(|scene| scene.world.as_ref())
        {
            globals.with_gains(&self.light_gains, &world.lightmap);
        }
        globals.screen = [
            self.swapchain.extent.width.max(1) as f32,
            self.swapchain.extent.height.max(1) as f32,
            0.0,
            0.0,
        ];
        self.globals.write(&gpu_frame, &globals);
        let world = frame.scene.and_then(|scene| scene.world.as_ref());
        self.gui_uniforms
            .write(&gpu_frame, &self.gui_frame(frame.ui_size, world));
        if let Some(scene) = frame.scene {
            self.prepare_pack_outline(&gpu_frame, scene);
        }

        let mut rec = gpu_frame.record()?;
        let cmd = rec.raw();
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            self.gpu_timer.begin(&self.device, cmd, self.frames.current);
            self.gpu_timer.pass("upload");
        }
        let inits = std::mem::take(&mut self.textures.pending_inits);
        self.textures.pending_init_bytes = 0;
        let updates = std::mem::take(&mut self.textures.pending_updates);
        super::texture_update::record(
            &self.layer.device,
            &mut self.textures.update_staging,
            &gpu_frame,
            &mut rec,
            &inits,
            &updates,
        );
        super::mesh_arena::record_all(&gpu_frame, &mut rec, &mut self.arenas());
        self.meshes.take_destroyed();
        self.index_lists.take_destroyed();
        self.particle_meshes.take_destroyed();
        self.line_meshes.take_destroyed();
        for buffer in self.quad_meshes.take_destroyed() {
            self.quad_sets.forget(buffer);
        }

        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe { self.gpu_timer.mark(&self.device, "upload") };
        self.record_pictures(&mut rec, frame.pictures);
        if let (Some(expand), Some(indirect)) = (&self.expand, &self.indirect) {
            let (entries, eye) = indirect.expanding();
            let bounds = self.occlusion.is_some();
            if entries > 0 {
                // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
                unsafe { self.gpu_timer.pass("expand") };
            }
            expand.record(&gpu_frame, &mut rec, (entries, eye, bounds));
            if entries > 0 {
                // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
                unsafe { self.gpu_timer.mark(&self.device, "expand") };
            }
        }

        // The terrain's occlusion culling: phase 1 picked before the scene's pass.
        let (draws, runs) = self
            .indirect
            .as_ref()
            .map_or((0, 0), |i| (i.gathered(), i.run_count()));
        let occluding = draws > 0
            && frame.scene.is_some_and(|scene| scene.world.is_some())
            && self.occlusion.as_ref().is_some_and(|o| o.ready());
        self.recording.occluding.set(occluding);
        if occluding && let Some(occlusion) = &mut self.occlusion {
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe {
                self.gpu_timer.pass("occlusion");
                occlusion.record_select(&self.device, cmd, self.frames.current, (draws, runs));
                self.gpu_timer.mark(&self.device, "occlusion");
            }
        }

        let clear_values = [
            vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: frame.clear_color,
                },
            },
            vk::ClearValue {
                depth_stencil: vk::ClearDepthStencilValue {
                    depth: super::frame::DEPTH_CLEAR,
                    stencil: 0,
                },
            },
        ];
        let chains = frame
            .scene
            .map(|scene| self.post_chains(scene))
            .unwrap_or_default();
        self.post.running(&chains);
        let outlined = chains
            .iter()
            .any(|c| c == super::post::record::OUTLINE_CHAIN);
        let effects = chains
            .iter()
            .any(|c| c != super::post::record::OUTLINE_CHAIN);
        if frame.scene.is_some_and(|scene| scene.world.is_some()) {
            self.frames.applied_post_effects.clear();
            self.frames.applied_post_effects.extend(
                chains
                    .iter()
                    .filter(|c| *c != super::post::record::OUTLINE_CHAIN)
                    .cloned(),
            );
        }
        let split = !chains.is_empty() && self.swapchain.depth_sampled;
        let index = image_index as usize;
        let main = self.main_image(acquired.image);
        let depth = self.swapchain.depth.0.map(|(image, _)| image);
        let mut scene_pass = ScenePass::new(&mut rec, (main, self.swapchain.rest), depth, index);
        // Culling reads the depth phase 1 leaves, as a post chain does.
        let start = if split || occluding {
            PassStart::SceneSplit
        } else {
            PassStart::Clear
        };
        scene_pass.begin(start, self.scene_target(index, start), &clear_values);

        let viewport = vk::Viewport {
            x: 0.0,
            y: 0.0,
            width: self.swapchain.extent.width as f32,
            height: self.swapchain.extent.height as f32,
            min_depth: 0.0,
            max_depth: 1.0,
        };
        let full_scissor = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent: self.swapchain.extent,
        };
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe {
            self.device.cmd_set_viewport(cmd, 0, &[viewport]);
            self.device.cmd_set_scissor(cmd, 0, &[full_scissor]);
        }

        let blur = frame
            .blur
            .filter(|blur| blur.radius > 0.0)
            // SAFETY: `device` is live, and the infos name only its own live handles.
            .filter(|_| unsafe { self.prepare_blur() });
        let (early, late) = match blur {
            Some(blur) => calls.split_at(blur.ui_split.min(calls.len())),
            None => (calls, &[][..]),
        };
        // With the HDR output, the UI after the last call that reads the
        // scene under it (the crosshair's invert, the vignette) goes into a
        // layer of its own, which the output pass lays over the scene at the
        // UI's brightness; with the menu blur, the UI over the blur.
        let layered = self.output.targets.is_some();
        let (early, late) = if layered && blur.is_none() {
            let reads_scene = |c: &quad::DrawCall| {
                matches!(
                    c.blend,
                    quad::BlendMode::Invert
                        | quad::BlendMode::Vignette
                )
            };
            early.split_at(early.iter().rposition(reads_scene).map_or(0, |i| i + 1))
        } else {
            (early, late)
        };

        // `GameRenderer.render`: the level (the outline's chain in it), the hand, the outline's
        // blit, then the requested chains. The hand clears the depth those chains read.
        // TODO(parity): vanilla draws the hand into a depth of its own when chains follow and
        // merges it in (`integrate3DHudDepth`), so they see the level's depth too.
        let resume = |scene_pass: &mut ScenePass<'_, '_>, start| {
            scene_pass.begin(start, self.scene_target(index, start), &[]);
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe {
                self.device.cmd_set_viewport(cmd, 0, &[viewport]);
                self.device.cmd_set_scissor(cmd, 0, &[full_scissor]);
            }
        };
        if let Some(scene) = frame.scene {
            let part = if split && outlined {
                ScenePart::World
            } else {
                ScenePart::All
            };
            let started = Instant::now();
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe { self.record_scene(cmd, scene, part, &mut scene_pass) };
            waits.record_scene = started.elapsed();
            if split && outlined {
                scene_pass.end();
                // SAFETY: live handles of this device, a recording command buffer, nothing in flight freed.
                unsafe { self.record_outline_post(scene_pass.recording(), (main, index), scene) };
                // Keeps the depth for the chains that follow.
                resume(
                    &mut scene_pass,
                    if effects {
                        PassStart::ResumeKeep
                    } else {
                        PassStart::Resume
                    },
                );
                // SAFETY: live handles of this device, a recording command buffer, nothing in flight freed.
                unsafe {
                    self.record_scene(cmd, scene, ScenePart::Hand, &mut scene_pass);
                    self.record_outline_blit(cmd, &chains);
                }
            }
            if split && effects {
                scene_pass.end();
                // SAFETY: live handles of this device, a recording command buffer, nothing in flight freed.
                unsafe {
                    self.record_effect_chains(scene_pass.recording(), (main, index), &chains);
                }
                resume(&mut scene_pass, PassStart::Resume);
            }
        }
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe { self.gpu_timer.counted_pass("ui") };
        let started = Instant::now();
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe { self.record_ui(cmd, frame, early, full_scissor) };
        waits.record_ui = started.elapsed();
        // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
        unsafe { self.gpu_timer.mark(&self.device, "ui") };

        scene_pass.end();
        if let Some(blur) = blur {
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe {
                self.record_blur(
                    &mut scene_pass,
                    main,
                    blur.radius,
                    frame,
                    if layered { &[] } else { late },
                );
                self.gpu_timer.mark(&self.device, "menu");
            }
        }
        let _ = scene_pass.finish();
        if layered {
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe { self.record_ui_layer(&mut rec, frame, late) };
        }
        let capture = self.capturing();
        let readback = if capture && !layered {
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe { self.record_capture(cmd, gpu_frame.slot(), image_index as usize) }
        } else {
            None
        };
        if self.output.targets.is_some() {
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe { self.gpu_timer.pass("output") };
            self.output.record(
                &mut rec,
                (image_index as usize, acquired.image),
                self.swapchain.extent,
                vk::ImageLayout::PRESENT_SRC_KHR,
            );
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe { self.gpu_timer.mark(&self.device, "output") };
            #[cfg(feature = "hdr")]
            if dynamic
                && let (Some(stats), Some(targets)) = (&self.hdr_stats, &self.output.targets)
            {
                stats.record(
                    &mut rec,
                    &gpu_frame,
                    targets.scene,
                    self.swapchain.extent,
                    self.output.settings.paper_white as f32,
                );
            }
        }
        // A screenshot of the HDR output: the frame as the display gets it
        // (HDR outputs), coded while the scene image and UI layer are still
        // sampled; then the SDR image, the UI layer laid over the scene image.
        #[cfg(feature = "hdr")]
        let hdr_shot = if layered && capture {
            self.output
                .record_hdr_shot(&mut rec, self.swapchain.extent)
                .unwrap_or_else(|e| {
                    melon_base::warn!("renderer: no HDR screenshot: {e:#}");
                    None
                })
        } else {
            None
        };
        let readback = if layered && capture {
            if !self.output.record_sdr(&mut rec, self.swapchain.extent) {
                self.output.record_merge(&mut rec, self.swapchain.extent);
            }
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            unsafe { self.record_capture(cmd, gpu_frame.slot(), image_index as usize) }
        } else {
            readback
        };
        #[cfg(feature = "hdr")]
        let readback = match (readback, hdr_shot) {
            // SAFETY: the command buffer is recording, and what it uses lives until the frame's fence.
            (Some(readback), Some(shot)) => Some(unsafe {
                self.record_hdr_capture(cmd, gpu_frame.slot(), readback, shot)
            }),
            (readback, shot) => {
                if let Some(shot) = shot {
                    self.output.retire_shot(shot);
                }
                readback
            }
        };
        self.gpu_timer.end(self.frames.current);
        let recorded = match rec.finish() {
            Ok(recorded) => recorded,
            Err(e) => {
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
            self.drop_capture(readback);
            return Err(e.into());
        }
        waits.submit = submitting.elapsed();
        waits.record =
            (submitting - recording).saturating_sub(waits.record_scene + waits.record_ui);
        for arena in self.arenas() {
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
}

/// The leading calls whose vertices all fit in the first `vertices`.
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
