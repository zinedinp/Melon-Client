//! Running the chains in a frame, and handing them to the renderer.

use majestix_core::backend::{
    Backend, Barrier, Commands, InPass as InPassOf, Recording as RecordingOf,
};
use majestix_core::desc::{Access, IndexType, Load, PassDesc, Region, Store};

use super::gpu::{CLEAR, Chain, ChainSource, Clear, DRAW, Dest, Post, Source};
use crate::SwapchainFlag;
use crate::query::Timer as _;
use crate::{Renderer, SceneFrame};
use miraculix::cast::Cast;

/// The chain glowing entities feed (`entity_outline.json`).
pub(crate) const OUTLINE_CHAIN: &str = "minecraft:entity_outline";

/// The chain vanilla blurs the screen behind a menu with (`blur.json`).
const BLUR_CHAIN: &str = "minecraft:blur";

/// The most bytes one buffer update writes.
const UPDATE_MAX: usize = 65536;

impl<P: crate::Platform> Renderer<P> {
    /// Loads these chains in place of the ones there are; those that can't be built are left
    /// out.
    pub fn set_post_chains(
        &mut self,
        sources: Vec<ChainSource<P::B>>,
        blit: Option<&super::shader::Compiled<P::B>>,
    ) -> Vec<(String, anyhow::Error)> {
        let mut failed = Vec::new();
        let sources = if self.swapchain.flags.on(SwapchainFlag::CanCopy) {
            sources
        } else {
            for source in sources {
                failed.push((
                    source.id,
                    anyhow::anyhow!("the swapchain image can't be copied from"),
                ));
            }
            Vec::new()
        };
        let (not_built, inits) = self.post.set_chains(sources);
        failed.extend(not_built);
        for init in inits {
            self.queue_init(init);
        }
        if let Err(e) = self.post.set_blit(self.swapchain.formats(), blit) {
            melon_base::warn!("Outline blit: {e:#}");
        }
        // Occlusion culling and Improved Transparency read the depth buffer too.
        let wanted = self.post.is_active() || self.cull.occlusion.is_some() || self.oit.wants_depth;
        let result = if wanted == self.swapchain.flags.on(SwapchainFlag::DepthSampled) {
            self.resize_post()
        } else {
            self.swapchain
                .flags
                .set(SwapchainFlag::DepthSampled, wanted);
            self.rebuild_targets_now()
        };
        if let Err(e) = result {
            melon_base::warn!("Post effects: {e:#}");
        }
        failed
    }

    /// Makes what the chains size with the screen, again.
    pub(crate) fn resize_post(&mut self) -> anyhow::Result<()> {
        let depth = self
            .swapchain
            .depth
            .filter(|_| self.swapchain.flags.on(SwapchainFlag::DepthSampled));
        // The chains run on what the world is drawn into.
        let own;
        let mains = match self.aa.scene() {
            Some(scene) => {
                own = vec![scene.texture; self.swapchain.mains.len()];
                &own
            }
            None => &self.swapchain.mains,
        };
        self.post.resize(self.swapchain.extent, mains, depth)
    }

    /// The chains this frame runs, in order: the outline's when an outlined entity is drawn
    /// (`LevelRenderer.currentFrameRendersEntityOutline`), then the ones the scene asks for.
    pub(crate) fn post_chains(&self, scene: &SceneFrame) -> Vec<String> {
        let mut out = Vec::new();
        if !scene.glowing.is_empty() && self.has_post_chain(OUTLINE_CHAIN) {
            out.push(OUTLINE_CHAIN.to_owned());
        }
        for id in &scene.post_effects {
            if self.has_post_chain(id) {
                out.push(id.clone());
            }
        }
        out
    }

    /// The outline's pass and chain, between the level and the hand (`LevelRenderer.render`);
    /// `main` is the frame's image `image_index`.
    pub(crate) fn record_outline_post(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        main: (crate::TexOf<P>, usize),
        scene: &SceneFrame,
    ) {
        begin_post::<P::B>(rec, &self.post);
        self.record_outline_pass(rec, scene);
        self.record_post_chain(rec, main, OUTLINE_CHAIN);
    }

    /// The requested chains, after the hand and the outline's blit
    /// (`GameRenderer.applyPostEffects`).
    pub(crate) fn record_effect_chains(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        main: (crate::TexOf<P>, usize),
        chains: &[String],
    ) {
        begin_post::<P::B>(rec, &self.post);
        for id in chains.iter().filter(|id| *id != OUTLINE_CHAIN) {
            self.record_post_chain(rec, main, id);
        }
    }

    /// Whether a resource pack brings its own menu blur: `blur.json` or a shader it names.
    /// Vanilla's own is drawn by [`Self::record_blur`], which looks the same for less.
    pub(crate) fn has_pack_blur(&self) -> bool {
        self.post
            .chains
            .get(BLUR_CHAIN)
            .is_some_and(|chain| chain.from_pack)
    }

    /// The pack's menu blur over `main` (`GameRenderer.processBlurEffect`).
    pub(crate) fn record_blur_chain(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        main: (crate::TexOf<P>, usize),
    ) {
        begin_post::<P::B>(rec, &self.post);
        self.record_post_chain(rec, main, BLUR_CHAIN);
    }

    /// `blitEntityOutline`.
    pub(crate) fn record_outline_blit(&self, ip: &mut crate::PassOf<'_, '_, P>, chains: &[String]) {
        if !chains.iter().any(|c| c == OUTLINE_CHAIN) {
            return;
        }
        let Some((pipeline, set)) = self.post.blit() else {
            return;
        };
        InPassOf::bind_pipeline(ip, pipeline);
        Commands::bind_set(ip, 0, set, &[]);
        InPassOf::draw(ip, 3, 1, 0, 0);
    }

    /// Whether the chain `id` is loaded.
    pub(crate) fn has_post_chain(&self, id: &str) -> bool {
        self.post.chains.contains_key(id)
    }

    /// Runs the chain `id`; `main` is the frame's image `image_index`.
    pub(crate) fn record_post_chain(
        &self,
        rec: &mut crate::RecOf<'_, P>,
        main: (crate::TexOf<P>, usize),
        id: &str,
    ) {
        let Some(chain) = self.post.chains.get(id) else {
            return;
        };
        self.gpu_timer.pass(rec, "post");
        let gui = self.gui_uniforms.set(self.frames.current);
        run_chain::<P::B>(rec, &self.post, chain, gui, main);
        self.gpu_timer.mark(rec, "post");
    }
}

impl<P: crate::Platform> Renderer<P> {
    /// Draws the glowing entities flat into the outline target.
    pub(crate) fn record_outline_pass(&self, rec: &mut crate::RecOf<'_, P>, scene: &SceneFrame) {
        use crate::RenderLayer;
        use crate::pipeline::world::{DrawLight, Mode};
        let Some(world) = &scene.world else {
            return;
        };
        let Some((outline, target)) = self.post.outline() else {
            return;
        };
        self.gpu_timer.pass(rec, "outline");
        // `LevelRenderer`'s outline pass starts from `ZERO_CLEAR_COLOR`.
        RecordingOf::barrier(
            rec,
            &[Barrier::discard(
                outline,
                Access::SAMPLED_READ,
                Access::COLOR_WRITE,
            )],
        );
        let mut in_pass = RecordingOf::begin_pass(rec, target, &CLEAR);
        self.set_full_view(&mut in_pass);
        self.recording.forget_all();
        if self.pack_outline.is_some() {
            self.record_pack_outline(&mut in_pass, scene);
        } else {
            let view_proj = self.world_view_projection(world, RenderLayer::Entities);
            for &(index, [r, g, b]) in &scene.glowing {
                let Some(entity) = scene.entities.get(index) else {
                    continue;
                };
                if !self.bind_world_pass(&mut in_pass, entity.atlas, Mode::Outline) {
                    continue;
                }
                let colour = [r, g, b].map(|c| f32::from(c) / 255.0);
                self.draw_world_mesh(
                    &mut in_pass,
                    entity.mesh,
                    (
                        view_proj * world.relative_to(entity.model, entity.origin),
                        glam::Vec3::ZERO,
                    ),
                    &DrawLight::tint([colour[0], colour[1], colour[2], 1.0]),
                    None,
                );
            }
        }
        drop(in_pass);
        RecordingOf::barrier(
            rec,
            &[Barrier::texture(
                outline,
                Access::COLOR_WRITE,
                Access::SAMPLED_READ,
            )],
        );
        self.gpu_timer.mark(rec, "outline");
    }

    /// Pack `rendertype_outline`.
    /// Writes the pack outline's blocks for this frame's glowing entities, before recording.
    pub(crate) fn prepare_pack_outline(
        &mut self,
        frame: &crate::GpuFrameOf<'_, P>,
        scene: &SceneFrame,
    ) {
        use crate::RenderLayer;
        use glam::{Mat4, Vec4};
        use melon_world::projection::world_projection;
        let Some(world) = &scene.world else {
            return;
        };
        if scene.glowing.is_empty() || self.pack_outline.is_none() {
            return;
        }
        let mut rotation = world.view;
        rotation.w_axis = Vec4::W;
        let view =
            world.bob * world.distortion * rotation * Mat4::from_translation(-world.eye_fraction());
        let proj = world_projection(
            world.fov_for(RenderLayer::Entities),
            self.aspect_ratio(),
            world.far,
        );
        let globals = crate::gui_blocks::Globals::of(&self.gui_frame((1.0, 1.0), Some(world)));
        let (textures, meshes) = (&self.memory.textures, &self.memory.meshes);
        let entities = scene.glowing.iter().filter_map(|&(index, [r, g, b])| {
            let entity = scene.entities.get(index)?;
            textures.list.get(entity.atlas.0)?;
            meshes.slot(entity.mesh.0)?;
            let colour = [r, g, b].map(|c| f32::from(c) / 255.0);
            Some((
                index,
                view * world.relative_to(entity.model, entity.origin),
                [colour[0], colour[1], colour[2], 1.0],
            ))
        });
        if let Some(pack) = self.pack_outline.as_mut() {
            pack.prepare(frame, proj, &globals, entities);
        }
    }

    fn record_pack_outline(&self, ip: &mut crate::PassOf<'_, '_, P>, scene: &SceneFrame) {
        use crate::memory::mesh_arena;
        let Some(pack) = self.pack_outline.as_ref() else {
            return;
        };
        if pack.drawn().next().is_none() {
            return;
        }
        InPassOf::bind_pipeline(ip, pack.pass);
        InPassOf::bind_index_buffer(ip, self.memory.meshes.index_buffer(), 0, IndexType::U16);
        let (blocks, base) = pack.set(self.frames.current);
        for (index, offset) in pack.drawn() {
            let entity = &scene.entities[index];
            let (Some(texture), Some(mesh)) = (
                self.memory.textures.list.get(entity.atlas.0),
                self.memory.meshes.slot(entity.mesh.0),
            ) else {
                continue;
            };
            Commands::bind_set(ip, 0, &texture.set, &[]);
            Commands::bind_set(ip, 1, blocks, &[base + offset]);
            let (buffer, first) = self.memory.meshes.location(mesh);
            self.bind_vertices(ip, buffer);
            let mut quad = 0;
            let end = mesh.count / 4;
            while quad < end {
                let n = (end - quad).min(mesh_arena::QUADS_PER_DRAW);
                InPassOf::draw_indexed(ip, n * 6, 1, 0, (first + quad * 4).wrapping_as::<i32>(), 0);
                quad += n;
            }
        }
    }
}

/// Before the chains of a frame: what the scene drew made readable, the
/// blocks written once they were rebuilt, the targets cleared once made.
fn begin_post<B: Backend>(rec: &mut B::Recording<'_>, post: &Post<B>) {
    let drawn = Barrier::memory(
        Access::COLOR_WRITE | Access::DEPTH_WRITE,
        Access::SAMPLED_READ | Access::COPY_READ,
    );
    let blocks = post.take_blocks();
    match blocks {
        Some((buffer, _)) => rec.barrier(&[
            drawn,
            Barrier::buffer(buffer, Access::UNIFORM_READ, Access::COPY_WRITE),
        ]),
        None => rec.barrier(&[drawn]),
    }
    if let Some((buffer, bytes)) = blocks {
        for (i, chunk) in bytes.chunks(UPDATE_MAX).enumerate() {
            rec.update_buffer(buffer, (i * UPDATE_MAX) as u64, chunk);
        }
        rec.barrier(&[Barrier::buffer(
            buffer,
            Access::COPY_WRITE,
            Access::UNIFORM_READ,
        )]);
    }
    post.main_dirty.set(true);
    if post.needs_init.replace(false) {
        clear_targets::<B>(rec, &post.init_clears(), Access::NONE);
    }
}

/// The passes of `chain`, each sampling its inputs and `gui` (set 1).
fn run_chain<B: Backend>(
    rec: &mut B::Recording<'_>,
    post: &Post<B>,
    chain: &Chain<B>,
    gui: &B::BindSet,
    main: (B::Texture, usize),
) {
    clear_targets::<B>(rec, &chain.run_clears(), Access::SAMPLED_READ);
    for pass in &chain.passes {
        if pass.inputs.contains(&Source::MainColor) && post.main_dirty.get() {
            snapshot_main::<B>(rec, post, main.0);
        }
        let Some(sets) = &pass.sets else {
            continue;
        };
        let Some((target, texture, between)) = post.target(chain, pass.output, main) else {
            continue;
        };
        rec.barrier(&[Barrier::texture(texture, between, Access::COLOR_WRITE)]);
        let mut drawing = rec.begin_pass(target, &DRAW);
        drawing.bind_pipeline(pass.pipeline);
        drawing.bind_sets(0, &[&sets[0], gui, &sets[1]]);
        drawing.draw(3, 1, 0, 0);
        drawing.end();
        rec.barrier(&[Barrier::texture(texture, Access::COLOR_WRITE, between)]);
        if pass.output == Dest::Main {
            post.main_dirty.set(true);
        }
    }
}

/// Copies the frame's image `main` into the texture the passes read `main` from.
fn snapshot_main<B: Backend>(rec: &mut B::Recording<'_>, post: &Post<B>, main: B::Texture) {
    let Some(snapshot) = post.snapshot() else {
        return;
    };
    rec.barrier(&[
        Barrier::texture(main, Access::COLOR_WRITE, Access::COPY_READ),
        Barrier::discard(snapshot, Access::SAMPLED_READ, Access::COPY_WRITE),
    ]);
    let whole = Region::whole(post.extent);
    rec.copy_texture(main, whole, snapshot, whole);
    rec.barrier(&[
        Barrier::texture(snapshot, Access::COPY_WRITE, Access::SAMPLED_READ),
        Barrier::texture(main, Access::COPY_READ, Access::COLOR_WRITE),
    ]);
    post.main_dirty.set(false);
}

/// Clears `targets` to their colours, each in a pass of its own; they were
/// last used as `from` and are left sampled.
fn clear_targets<B: Backend>(rec: &mut B::Recording<'_>, targets: &[Clear<'_, B>], from: Access) {
    if targets.is_empty() {
        return;
    }
    let to_clear: Vec<_> = targets
        .iter()
        .map(|&(_, texture, _)| Barrier::discard(texture, from, Access::COLOR_WRITE))
        .collect();
    rec.barrier(&to_clear);
    for &(target, _, color) in targets {
        let colors = [(Load::ClearColor(color), Store::Keep)];
        let desc = PassDesc {
            colors: &colors,
            depth: None,
        };
        rec.begin_pass(target, &desc).end();
    }
    let to_read: Vec<_> = targets
        .iter()
        .map(|&(_, texture, _)| {
            Barrier::texture(texture, Access::COLOR_WRITE, Access::SAMPLED_READ)
        })
        .collect();
    rec.barrier(&to_read);
}
