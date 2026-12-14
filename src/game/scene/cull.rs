//! What the camera sees: sections, block entities, entities, leads, heads.

use glam::IVec3;

use super::view::FrameView;
use crate::game::InWorld;
use crate::game::level_meshes::VisibleChunks;
use crate::game::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_render::MeshId;
use melon_settings::options::Config;
use melon_shaderpack::ir::Switch;
use melon_world::culling::{Culler, occlusion};
use melon_world::dimension::Skybox;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::leash::Lead;
use melon_world::fog::FogType;

/// Whether cave culling uses vanilla's smart cull of distant sections;
/// `MELON_NO_SMART_CULL` turns it off.
fn smart_cull() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("MELON_NO_SMART_CULL").is_none())
}

/// What only a shader pack's shadow camera sees, for its shadow pass alone.
pub(super) struct ShadowOnly {
    pub entities: Vec<i32>,
    /// The moving block entities' mesh, relative to its block.
    pub block_entities: Option<(MeshId, IVec3)>,
}

/// What survived culling this frame.
pub(super) struct Culled {
    pub chunks: VisibleChunks,
    pub block_entities: [Option<(MeshId, IVec3)>; 2],
    pub entities: Vec<i32>,
    pub shadow_only: ShadowOnly,
    pub leads: Vec<(i32, Lead)>,
    pub heads: Vec<[i32; 3]>,
    /// The own body is in the frustum (it is only drawn in third person).
    pub own_visible: bool,
}

impl InWorld {
    /// A shader pack's shadow camera as a culler: no fog, no cave culling
    /// (a shadow falls from what the eye can't see). `None` without a
    /// shadow pass.
    fn shadow_culler(
        &self,
        renderer: &ActiveRenderer,
        view: &FrameView,
    ) -> Option<Culler<'static>> {
        let eye = view.camera.position;
        let sun_angle = view.look.atmosphere.day.sun_angle;
        let culling = renderer.pack_shadow_culling(eye, sun_angle)?;
        Some(Culler::new(
            melon_world::culling::frustum::Frustum::from_view_projection(culling),
            None,
            eye,
            self.level.height(),
            melon_world::culling::CullSettings {
                occlusion: false,
                ..Default::default()
            },
        ))
    }

    /// What a shader pack's shadow pass draws of the terrain: the sections
    /// in its camera's view. `None` without a shadow pass.
    pub(super) fn shadow_sections(
        &mut self,
        renderer: &ActiveRenderer,
        view: &FrameView,
    ) -> Option<melon_render::ShadowDraw> {
        let culler = self.shadow_culler(renderer, view)?;
        Some(self.meshes.shadow_sections(&culler))
    }

    /// The entities the shadow camera sees and the camera's `seen` lacks,
    /// while the shadow pass draws entities (`shadowEntities`, or players
    /// for `shadowPlayer`).
    fn shadow_entities(
        &self,
        renderer: &ActiveRenderer,
        (view, culler): (&FrameView, Option<&Culler<'_>>),
        seen: &[i32],
    ) -> Vec<i32> {
        let (Some(switches), Some(culler)) = (renderer.pack_switches(), culler) else {
            return Vec::new();
        };
        if !switches.on(Switch::ShadowEntities) && !switches.on(Switch::ShadowPlayer) {
            return Vec::new();
        }
        let mut ids =
            crate::game::entities::visible_entities(&self.entities, culler, view.partial, |pos| {
                self.meshes.section_compiled(pos)
            });
        let mut seen = seen.to_vec();
        seen.sort_unstable();
        ids.retain(|id| {
            seen.binary_search(id).is_err()
                && (switches.on(Switch::ShadowEntities)
                    || self
                        .entities
                        .get(*id)
                        .is_some_and(|e| e.kind == EntityKind::Player))
        });
        ids
    }

    /// Whether `eye` is inside a block that is drawn.
    fn in_drawn_block(&self, eye: glam::DVec3) -> bool {
        let p = eye.floor().as_ivec3();
        self.level
            .block_state(p.x, p.y, p.z)
            .is_some_and(melon_world::block::state_flags::is_drawn)
    }

    /// Culls the level against the camera, fog and cave occlusion.
    pub(super) fn cull(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        view: &FrameView,
        aspect: f32,
        config: &Config,
    ) -> Culled {
        // Awake by the time the sections are culled, after the caves and the resort.
        self.meshes.wake_cull_helpers();
        let shadow_culler = self.shadow_culler(renderer, view);
        let camera = &view.camera;
        let (min_y, height) = self.level.height();
        let mut cull = config.cull;
        // A spectator inside a block sees past the caves.
        cull.occlusion &= !(view.spectator && self.in_drawn_block(camera.position));
        let culler = Culler::new(
            camera.frustum_with_fov(aspect, camera.fov.max(f32::from(config.fov))),
            None,
            camera.position,
            (min_y, height),
            cull,
        );
        let look = &view.look;
        let culler =
            if look.fog_type != FogType::Atmospheric || look.atmosphere.skybox == Skybox::None {
                culler.with_fog(look.fog.environmental_end)
            } else {
                culler
            };
        let section = culler.section_of(camera.position);
        let view_distance = i32::from(config.render_distance);
        let level = &self.level;
        let eye = smart_cull().then_some(occlusion::Eye {
            position: camera.position,
            min_y,
        });
        let traced = self
            .debug
            .entries()
            .is_enabled(melon_gui::hud::debug_entries::Entry::ChunkSectionPaths);
        let grid_shown = self
            .debug
            .entries()
            .is_enabled(melon_gui::hud::debug_entries::Entry::ChunkSectionStatus);
        let mask = self
            .occlusion
            .update(section, level.revision(), view_distance, traced, || {
                level
                    .occlusion_job(section, view_distance, eye)
                    .traced(traced)
            });
        let culler = culler.with_occlusion(mask);
        self.debug_state.section_grid = grid_shown.then(|| {
            crate::game::debug::info::section_grid(
                level,
                &self.meshes,
                &culler,
                ((section.0, section.2), view_distance),
            )
        });
        self.profiler.mark("cull caves");
        self.meshes.resort(renderer, camera.position);
        self.profiler.mark("cull resort");
        let chunks = self
            .meshes
            .visible_sections(&culler, renderer.expands_terrain());
        self.profiler.mark("cull sections");

        let (block_entities, shadow_block_entities) = self.block_entity_meshes.update(
            renderer,
            (&self.block_entities, &self.level, &assets.models),
            (&culler, shadow_culler.as_ref()),
            view.level_partial,
        );
        self.profiler.mark("cull block entities");
        let entities =
            crate::game::entities::visible_entities(&self.entities, &culler, view.partial, |pos| {
                self.meshes.section_compiled(pos)
            });
        let leads = crate::game::leads::visible_leads(
            &self.entities,
            &self.level,
            self.joined.session.info.entity_id,
            self.player.rope_hold(config.main_hand),
            &culler,
            view.partial,
        );
        let heads = crate::game::heads::visible_heads(&self.level, &culler);
        let (min, max) = self.player.render_bounds();
        let own_visible = culler.sees_entity(min, max);
        // After the camera's culler, which holds the cave mask.
        let shadow_entities =
            self.shadow_entities(renderer, (view, shadow_culler.as_ref()), &entities);
        Culled {
            chunks,
            block_entities,
            shadow_only: ShadowOnly {
                entities: shadow_entities,
                block_entities: shadow_block_entities,
            },
            entities,
            leads,
            heads,
            own_visible,
        }
    }
}
