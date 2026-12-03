//! Running the chains in a frame, and handing them to the renderer.

use ash::vk;
use majestix_vk::{Barriers, Image, ImageBarrier, InPass, MemoryBarrier, Recording, Scope};

use super::gpu::{COLOR_LAYER, ChainSource, Dest, READABLE, Source};
use crate::SwapchainFlag;
use crate::{Renderer, SceneFrame};
use miraculix::cast::Cast;

/// A colour image's one mip and layer.
const COLOR: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

/// The chain glowing entities feed (`entity_outline.json`).
pub(crate) const OUTLINE_CHAIN: &str = "minecraft:entity_outline";

/// Stages and accesses of the barriers around the chains.
const STAGES_AROUND: vk::PipelineStageFlags2 = vk::PipelineStageFlags2::from_raw(
    vk::PipelineStageFlags2::FRAGMENT_SHADER.as_raw()
        | vk::PipelineStageFlags2::ALL_TRANSFER.as_raw()
        | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT.as_raw(),
);
/// What a pass's output saw last: sampled, cleared, copied or drawn into.
const BEFORE_PASS: Scope = Scope::new(
    STAGES_AROUND,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw()
            | vk::AccessFlags2::TRANSFER_WRITE.as_raw(),
    ),
);
/// A pass's output as its attachment.
const ATTACHMENT: Scope = Scope::new(
    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE.as_raw(),
    ),
);
/// What a pass's output may see next: sampled, copied or drawn into.
const AFTER_PASS: Scope = Scope::new(
    STAGES_AROUND,
    vk::AccessFlags2::from_raw(
        vk::AccessFlags2::SHADER_SAMPLED_READ.as_raw()
            | vk::AccessFlags2::TRANSFER_READ.as_raw()
            | vk::AccessFlags2::COLOR_ATTACHMENT_READ.as_raw(),
    ),
);

impl<P: crate::OnVulkan> Renderer<P> {
    /// Loads these chains in place of the ones there are; those that can't be built are left
    /// out.
    pub fn set_post_chains(
        &mut self,
        sources: Vec<ChainSource>,
        blit: Option<&super::shader::Compiled>,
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
        let gui_layout = match self.layer.device.set_layout(&melon_base::gfx::ui::uniforms::LAYOUT) {
            Ok(layout) => layout,
            Err(e) => {
                melon_base::warn!("Post effects: {e}");
                return failed;
            }
        };
        failed.extend(
            self.post
                .set_chains(gui_layout, sources),
        );
        if let Err(e) = self.post.set_blit(self.swapchain.formats(), blit) {
            melon_base::warn!("Outline blit: {e:#}");
        }
        // Occlusion culling reads the depth buffer too.
        let wanted = self.post.is_active() || self.cull.occlusion.is_some();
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
            .filter(|_| self.swapchain.flags.on(SwapchainFlag::DepthSampled))
            .map(|depth| depth.image());
        let views: Vec<_> = self.swapchain.mains.iter().filter_map(majestix_vk::Texture::view).collect();
        self.post.resize(self.swapchain.raw_extent(), &views, depth)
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
    /// `main` is the swapchain's image `image_index`.
    pub(crate) fn record_outline_post(
        &self,
        rec: &mut Recording<'_>,
        main: (Image, usize),
        scene: &SceneFrame,
    ) {
        self.begin_post(rec);
        self.record_outline_pass(rec, scene);
        self.record_post_chain(rec, main, OUTLINE_CHAIN);
    }

    /// The requested chains, after the hand and the outline's blit
    /// (`GameRenderer.applyPostEffects`).
    pub(crate) fn record_effect_chains(
        &self,
        rec: &mut Recording<'_>,
        main: (Image, usize),
        chains: &[String],
    ) {
        self.begin_post(rec);
        for id in chains.iter().filter(|id| *id != OUTLINE_CHAIN) {
            self.record_post_chain(rec, main, id);
        }
    }

    /// `blitEntityOutline`.
    pub(crate) fn record_outline_blit(&self, ip: &mut InPass<'_, '_>, chains: &[String]) {
        if !chains.iter().any(|c| c == OUTLINE_CHAIN) {
            return;
        }
        let Some((pipeline, set)) = self.post.blit() else {
            return;
        };
        ip.bind_pipeline(pipeline);
        majestix_core::backend::Commands::bind_set(ip, 0, &set, &[]);
        ip.draw(3, 1, 0, 0);
    }

    /// Whether the chain `id` is loaded.
    pub(crate) fn has_post_chain(&self, id: &str) -> bool {
        self.post.chains.contains_key(id)
    }

    /// Before the chains of a frame.
    pub(crate) fn begin_post(&self, rec: &mut Recording<'_>) {
        rec.barrier(&Barriers {
            memory: &[MemoryBarrier {
                src: Scope::new(
                    vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
                        | vk::PipelineStageFlags2::LATE_FRAGMENT_TESTS,
                    vk::AccessFlags2::COLOR_ATTACHMENT_WRITE
                        | vk::AccessFlags2::DEPTH_STENCIL_ATTACHMENT_WRITE,
                ),
                dst: Scope::new(
                    vk::PipelineStageFlags2::FRAGMENT_SHADER
                        | vk::PipelineStageFlags2::ALL_TRANSFER,
                    vk::AccessFlags2::SHADER_SAMPLED_READ | vk::AccessFlags2::TRANSFER_READ,
                ),
            }],
            ..Barriers::default()
        });
        self.post.main_dirty.set(true);
        if self.post.needs_init.replace(false) {
            let mut images = self.post.internal_images();
            images.extend(self.post.outline().map(|(o, _)| (o, [0.0; 4])));
            clear_targets(rec, &images, vk::ImageLayout::UNDEFINED);
        }
    }

    /// Runs the chain `id`; `main` is the swapchain's image `image_index`.
    pub(crate) fn record_post_chain(
        &self,
        rec: &mut Recording<'_>,
        main: (Image, usize),
        id: &str,
    ) {
        let Some(chain) = self.post.chains.get(id) else {
            return;
        };
        self.gpu_timer.pass(rec, "post");
        clear_targets(rec, &chain.run_clears(), READABLE);
        let gui = *self.gui_uniforms.set(self.frames.current);
        for pass in &chain.passes {
            if pass.inputs.contains(&Source::MainColor) && self.post.main_dirty.get() {
                self.snapshot_main(rec, main.0);
            }
            let Some(sets) = pass.sets else {
                continue;
            };
            let Some((target, image, between)) = self.post.target(chain, pass.output, main) else {
                continue;
            };
            let attachment = vk::ImageLayout::ATTACHMENT_OPTIMAL;
            rec.barrier(&Barriers {
                images: &[ImageBarrier::whole(
                    image,
                    BEFORE_PASS,
                    ATTACHMENT,
                    between,
                    attachment,
                )],
                ..Barriers::default()
            });
            let extent = target.extent();
            {
                let mut drawing = rec.begin_pass(target, &[]);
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
                drawing.bind_pipeline(pass.pipeline);
                drawing.bind_descriptor_sets(
                    vk::PipelineBindPoint::GRAPHICS,
                    pass.layout,
                    0,
                    &[sets[0], gui, sets[1]],
                    &[],
                );
                drawing.draw(3, 1, 0, 0);
            }
            rec.barrier(&Barriers {
                images: &[ImageBarrier::whole(
                    image, ATTACHMENT, AFTER_PASS, attachment, between,
                )],
                ..Barriers::default()
            });
            if pass.output == Dest::Main {
                self.post.main_dirty.set(true);
            }
        }
        self.gpu_timer.mark(rec, "post");
    }

    /// Copies the swapchain's image `main` into the image the passes read `main` from.
    fn snapshot_main(&self, rec: &mut Recording<'_>, main: Image) {
        let Some(snapshot) = self.post.snapshot() else {
            return;
        };
        // Drawn into, or sampled by the passes before.
        let used = Scope::new(
            vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT
                | vk::PipelineStageFlags2::FRAGMENT_SHADER,
            vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        );
        let read = Scope::new(
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_READ,
        );
        let written = Scope::new(
            vk::PipelineStageFlags2::COPY,
            vk::AccessFlags2::TRANSFER_WRITE,
        );
        let (rest, src, dst) = (
            melon_base::gfx::vulkan::pass::ATTACHMENT,
            vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            vk::ImageLayout::TRANSFER_DST_OPTIMAL,
        );
        rec.barrier(&Barriers {
            images: &[
                ImageBarrier::whole(main, used, read, rest, src),
                ImageBarrier::whole(
                    snapshot,
                    Scope::new(used.stages, vk::AccessFlags2::NONE),
                    written,
                    vk::ImageLayout::UNDEFINED,
                    dst,
                ),
            ],
            ..Barriers::default()
        });
        rec.copy_image(
            main,
            src,
            snapshot,
            dst,
            &[vk::ImageCopy {
                src_subresource: COLOR_LAYER,
                src_offset: vk::Offset3D::default(),
                dst_subresource: COLOR_LAYER,
                dst_offset: vk::Offset3D::default(),
                extent: snapshot.extent(),
            }],
        );
        rec.barrier(&Barriers {
            images: &[
                ImageBarrier::whole(
                    snapshot,
                    written,
                    Scope::new(
                        vk::PipelineStageFlags2::FRAGMENT_SHADER,
                        vk::AccessFlags2::SHADER_SAMPLED_READ,
                    ),
                    dst,
                    READABLE,
                ),
                ImageBarrier::whole(main, read, ATTACHMENT, src, rest),
            ],
            ..Barriers::default()
        });
        self.post.main_dirty.set(false);
    }
}

impl<P: crate::OnVulkan> Renderer<P> {
    /// Draws the glowing entities flat into the outline target.
    pub(crate) fn record_outline_pass(&self, rec: &mut Recording<'_>, scene: &SceneFrame) {
        use crate::RenderLayer;
        use crate::pipeline::world::{DrawLight, Mode};
        use melon_base::gfx::vulkan::pass;
        let Some(world) = &scene.world else {
            return;
        };
        let Some((outline, target)) = self.post.outline() else {
            return;
        };
        self.gpu_timer.pass(rec, "outline");
        // `LevelRenderer`'s outline pass starts from `ZERO_CLEAR_COLOR`.
        clear_targets(rec, &[(outline, [0.0; 4])], READABLE);
        rec.barrier(&majestix_vk::Barriers {
            images: &[pass::color_in(outline, READABLE)],
            ..majestix_vk::Barriers::default()
        });
        let mut in_pass = rec.begin_pass(target, &[]);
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
        rec.barrier(&majestix_vk::Barriers {
            images: &[pass::color_out(outline, READABLE, pass::AFTER)],
            ..majestix_vk::Barriers::default()
        });
        self.gpu_timer.mark(rec, "outline");
    }

    /// Pack `rendertype_outline`.
    /// Writes the pack outline's blocks for this frame's glowing entities, before recording.
    pub(crate) fn prepare_pack_outline(
        &mut self,
        frame: &majestix_vk::Frame<'_>,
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

    fn record_pack_outline(&self, ip: &mut InPass<'_, '_>, scene: &SceneFrame) {
        use crate::memory::mesh_arena;
        let Some(pack) = self.pack_outline.as_ref() else {
            return;
        };
        if pack.drawn().next().is_none() {
            return;
        }
        ip.bind_pipeline(pack.pass);
        ip.bind_index_buffer(self.memory.meshes.index_buffer(), 0, vk::IndexType::UINT16);
        let blocks = pack.set(self.frames.current);
        for (index, offset) in pack.drawn() {
            let entity = &scene.entities[index];
            let (Some(texture), Some(mesh)) = (
                self.memory.textures.list.get(entity.atlas.0),
                self.memory.meshes.slot(entity.mesh.0),
            ) else {
                continue;
            };
            ip.bind_descriptor_sets(
                vk::PipelineBindPoint::GRAPHICS,
                crate::pipeline::layout_of(pack.pass),
                0,
                &[texture.set, blocks],
                &[offset],
            );
            let (buffer, base) = self.memory.meshes.location(mesh);
            self.bind_vertices(ip, buffer);
            let mut quad = 0;
            let end = mesh.count / 4;
            while quad < end {
                let n = (end - quad).min(mesh_arena::QUADS_PER_DRAW);
                ip.draw_indexed(n * 6, 1, 0, (base + quad * 4).wrapping_as::<i32>(), 0);
                quad += n;
            }
        }
    }
}

/// Clears `images` to their colours; they come from `from` and are left readable.
fn clear_targets(rec: &mut Recording<'_>, images: &[(Image, [f32; 4])], from: vk::ImageLayout) {
    if images.is_empty() {
        return;
    }
    let src = if from == vk::ImageLayout::UNDEFINED {
        Scope::NONE
    } else {
        Scope::new(
            vk::PipelineStageFlags2::FRAGMENT_SHADER
                | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
            vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
        )
    };
    let cleared = Scope::new(
        vk::PipelineStageFlags2::ALL_TRANSFER,
        vk::AccessFlags2::TRANSFER_WRITE,
    );
    let readable = Scope::new(
        vk::PipelineStageFlags2::FRAGMENT_SHADER | vk::PipelineStageFlags2::COLOR_ATTACHMENT_OUTPUT,
        vk::AccessFlags2::SHADER_SAMPLED_READ
            | vk::AccessFlags2::COLOR_ATTACHMENT_READ
            | vk::AccessFlags2::COLOR_ATTACHMENT_WRITE,
    );
    let dst = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
    let to_clear: Vec<_> = images
        .iter()
        .map(|&(image, _)| ImageBarrier::whole(image, src, cleared, from, dst))
        .collect();
    rec.barrier(&Barriers {
        images: &to_clear,
        ..Barriers::default()
    });
    for &(image, color) in images {
        rec.clear_color_image(image, dst, vk::ClearColorValue { float32: color }, &[COLOR]);
    }
    let to_read: Vec<_> = images
        .iter()
        .map(|&(image, _)| ImageBarrier::whole(image, cleared, readable, dst, READABLE))
        .collect();
    rec.barrier(&Barriers {
        images: &to_read,
        ..Barriers::default()
    });
}
