//! The 3D frame, gathered step by step: the view, what it sees, then the
//! entity, particle, overlay and sky layers.

mod cull;
mod entities;
mod overlays;
mod pack;
mod particles;
mod sky;
mod view;

pub(super) use overlays::OverlayInput;
pub(super) use view::FrameView;

use super::InWorld;
use super::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_gui::hud::debug::RenderStats;
use melon_render::{ImprovedFog, SceneFrame, Sky, WorldDraw};
use melon_settings::options::Config;
use melon_settings::options::Toggle;
use melon_world::lightmap;
use miraculix::cast::Cast;
use std::time::Instant;

/// The font debug labels are written with, and its pages.
pub(super) type DebugFont<'a> = (
    &'a melon_gui::text::font::Font,
    &'a [melon_base::gfx::TextureId],
);

impl InWorld {
    /// F3's counts of what the scene draws.
    fn render_stats(
        &self,
        chunks: &crate::game::level_meshes::VisibleChunks,
        entities_drawn: usize,
        particles: (usize, usize),
    ) -> RenderStats {
        RenderStats {
            sections_drawn: chunks.count.drawn,
            sections_total: chunks.count.total,
            vertices_drawn: chunks.count.vertices,
            terrain_draws: chunks.count.draws,
            entities_drawn,
            entities_total: self.entities.len() + 1,
            particles,
        }
    }

    /// The world part of the scene: the terrain, the camera and the light.
    fn world_draw(
        &self,
        assets: &WorldResources,
        view: &FrameView,
        chunks: crate::game::level_meshes::VisibleChunks,
        pack: melon_render::PackWorld,
    ) -> WorldDraw {
        let camera = &view.camera;
        WorldDraw {
            chunks: chunks.solid,
            cutout: chunks.cutout,
            translucent: chunks.translucent,
            sections: chunks.sections,
            atlas: assets.atlas,
            view: camera.view,
            eye: camera.position,
            game_time: (self
                .clocks
                .game_time()
                .rem_euclid(24000)
                .nearest_as::<f32>()
                + view.level_partial)
                / 24000.0,
            fov_y_degrees: camera.fov,
            hand_fov_y_degrees: view.hand_fov,
            far: camera.far,
            ambient: {
                let eye = self.player.tick_eye().floor().as_ivec3();
                let (block, sky) = self.level.light_at(eye.x, eye.y, eye.z);
                lightmap::sample_lit(block, sky, &view.lightmap)
            },
            lightmap: view.lightmap,
            fog: view.look.fog,
            cardinal: self.level_info.dimension_type.cardinal_light.relative(),
            distortion: view.distortion,
            bob: camera.bob,
            section_slots: chunks.slots,
            pack,
        }
    }

    /// This frame's 3D scene: the chunks and entities the camera can see.
    pub fn scene(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        aspect: f32,
        now: Instant,
        config: &Config,
        font: DebugFont<'_>,
    ) -> (SceneFrame, RenderStats) {
        let view = self.frame_view(
            assets,
            aspect,
            now,
            config,
            (renderer.block_gain(), renderer.pack_switches()),
        );
        self.profiler.mark("view");
        self.debug_state.lightmap = Some(view.lightmap);
        let cull::Culled {
            chunks,
            block_entities,
            entities: visible,
            shadow_entities,
            leads,
            heads,
            own_visible,
        } = self.cull(renderer, assets, &view, aspect, config);
        self.profiler.mark("cull");

        let mut layer = self.entity_layer(
            renderer,
            assets,
            entities::EntityInput {
                view: &view,
                visible: &visible,
                shadow_only: &shadow_entities,
                leads,
                heads,
                block_entities,
                own_visible,
                aspect,
                config,
            },
        );
        self.profiler.mark("entities");
        let mut particle_draws = std::mem::take(&mut self.spare_particles);
        particle_draws.clear();
        let particles = self.particle_layer(
            renderer,
            assets,
            &particles::ParticleInput {
                camera: &view.camera,
                aspect,
                partial: view.level_partial,
            },
            &mut particle_draws,
        );
        self.profiler.mark("particles");
        let lines = self.overlay_layer(
            renderer,
            assets,
            &overlays::OverlayInput {
                camera: &view.camera,
                aspect,
                fov_setting: f32::from(config.fov),
                visible: &visible,
                partial: view.partial,
                high_contrast: config.toggles.on(Toggle::HighContrastBlockOutline),
                font,
            },
            &mut layer.draws,
        );
        self.profiler.mark("overlays");
        let sky = self.sky_layer(renderer, assets, &view, config, aspect);
        self.profiler.mark("sky");
        let pack = self.pack_world(&view, config);
        let mut shadow = self.shadow_sections(renderer, &view);
        if let Some(shadow) = &mut shadow {
            shadow.entities.append(&mut layer.shadow_draws);
        }
        self.profiler.mark("shadow");

        let stats = self.render_stats(&chunks, layer.drawn, particles);
        let camera = &view.camera;
        // `LevelRenderer.render`'s `renderSky`: not under a boss's world fog.
        let sky_shown = !self.hud.bosses.creates_world_fog();
        let scene = SceneFrame {
            sky: sky_shown.then(|| Sky {
                cubemap: None,
                view: melon_world::sky::rotation_view(camera.bob * camera.view),
                fov_y_degrees: camera.fov,
                celestials: sky.celestials,
                occluder: sky.occluder,
            }),
            world: Some(self.world_draw(assets, &view, chunks, pack)),
            entities: layer.draws,
            particles: particle_draws,
            clouds: sky.clouds,
            weather: sky.weather,
            lines,
            glint_item: Some(assets.glint.item),
            glint_armor: Some(assets.glint.armor),
            glowing: layer.glowing,
            post_effects: self.requested_post_effects(),
            shadow,
            improved_fog: ImprovedFog::of(
                config.toggles.on(Toggle::ImprovedFog),
                config.toggles.on(Toggle::ImprovedTransparency),
            ),
            oit: config.toggles.on(Toggle::Oit),
        };
        (scene, stats)
    }

    /// `GameRenderer.update`'s chains: `end_of_frame`, then the player's. The spectated
    /// entity's (`checkEntityPostEffect`) would follow, but Melon's camera never leaves the
    /// player yet (no `ClientboundSetCameraPacket`).
    fn requested_post_effects(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(1 + self.post_effects.len());
        out.push(melon_render::post::load::END_OF_FRAME.to_owned());
        out.extend(self.post_effects.iter().cloned());
        out
    }

    /// Takes back a drawn [`SceneFrame`], so the next frame reuses its buffers.
    pub fn recycle(&mut self, scene: SceneFrame) {
        if let Some(world) = scene.world {
            self.meshes.recycle(
                (world.chunks, world.cutout, world.translucent),
                world.sections,
            );
        }
        if let Some(shadow) = scene.shadow {
            self.meshes.recycle_shadow(shadow);
        }
        self.spare_entities = scene.entities;
        self.spare_particles = scene.particles;
    }
}
