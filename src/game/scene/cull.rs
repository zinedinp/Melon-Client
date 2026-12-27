//! What the camera sees: sections, block entities, entities, leads, heads, signs.

use glam::IVec3;

use super::view::FrameView;
use crate::game::InWorld;
use crate::game::invisibility::DrawnEntities;
use crate::game::level_meshes::VisibleChunks;
use crate::game::signs::SignMeshes;
use crate::game::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_render::MeshId;
use melon_settings::options::Config;
use melon_shaderpack::ir::Switch;
use melon_world::culling::{Culler, occlusion};
use melon_world::dimension::Skybox;
use melon_world::entity::leash::Lead;
use melon_world::fog::FogType;
use melon_world::level::Level;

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
    /// Whether the own body casts a shadow (`shadowEntities` or
    /// `shadowPlayer`, not as a spectator), wherever the camera is.
    pub own_body: bool,
    /// The placed player heads only the shadow camera sees.
    pub heads: Vec<[i32; 3]>,
}

/// The blocks drawn beside the level's and the block entities' meshes.
pub(super) struct Placed {
    /// The player heads with a profile.
    pub heads: Vec<[i32; 3]>,
    /// The signs with text.
    pub signs: Vec<[i32; 3]>,
    /// The spawners with a mob inside.
    pub spawners: Vec<[i32; 3]>,
}

impl Placed {
    /// Those `culler` lets through.
    fn visible(level: &Level, signs: &SignMeshes, culler: &Culler<'_>) -> Self {
        Self {
            heads: crate::game::heads::visible_heads(level, culler),
            signs: signs.visible(culler),
            spawners: crate::game::spawners::visible_spawners(level, culler),
        }
    }
}

/// What survived culling this frame.
pub(super) struct Culled {
    pub chunks: VisibleChunks,
    pub block_entities: [Option<(MeshId, IVec3)>; 2],
    pub entities: Vec<i32>,
    pub shadow_only: ShadowOnly,
    pub leads: Vec<(i32, Lead)>,
    pub placed: Placed,
    /// The own body is in the frustum (it is only drawn in third person).
    pub own_visible: bool,
}

impl InWorld {
    /// A shader pack's shadow camera as a culler: no fog, no cave culling
    /// (a shadow falls from what the eye can't see); its frustum unless
    /// `shadow.culling` is off, and its reach. `None` without a shadow pass.
    fn shadow_culler(
        &self,
        renderer: &ActiveRenderer,
        view: &FrameView,
    ) -> Option<Culler<'static>> {
        let eye = view.camera.position;
        let sun_angle = view.look.atmosphere.day.sun_angle;
        let culling = renderer.pack_shadow_culling(eye, sun_angle)?;
        let culler = Culler::new(
            melon_world::culling::frustum::Frustum::from_view_projection(culling.view_proj),
            None,
            eye,
            self.level.height(),
            melon_world::culling::CullSettings {
                frustum: culling.frustum,
                occlusion: false,
                ..Default::default()
            },
        );
        let culler = match culling.reach {
            Some(reach) => culler.with_reach(reach),
            None => culler,
        };
        Some(match culling.keep {
            Some(keep) => culler.with_keep(keep),
            None => culler,
        })
    }

    /// What a shader pack's shadow pass draws of the terrain: the sections
    /// in its camera's view. `None` without a shadow pass.
    pub(super) fn shadow_sections(
        &mut self,
        renderer: &ActiveRenderer,
        view: &FrameView,
    ) -> Option<melon_render::ShadowDraw> {
        let culler = self.shadow_culler(renderer, view)?;
        // Nothing to cull when the pass draws no terrain.
        let terrain = renderer
            .pack_switches()
            .is_some_and(|s| s.on(Switch::ShadowTerrain) || s.on(Switch::ShadowTranslucent));
        if !terrain {
            return Some(melon_render::ShadowDraw::default());
        }
        Some(self.meshes.shadow_sections(&culler))
    }

    /// Whether a shadow pass draws the own body: Iris's local player, with
    /// the entities or `shadowPlayer`, unless a spectator.
    fn own_shadow(renderer: &ActiveRenderer, view: &FrameView) -> bool {
        !view.spectator
            && renderer
                .pack_switches()
                .is_some_and(|s| s.on(Switch::ShadowEntities) || s.on(Switch::ShadowPlayer))
    }

    /// The placed player heads the shadow camera (`culler`) sees and the
    /// camera's `seen` lacks.
    fn shadow_heads(&self, culler: Option<&Culler<'_>>, seen: &[[i32; 3]]) -> Vec<[i32; 3]> {
        let Some(culler) = culler else {
            return Vec::new();
        };
        let mut heads = crate::game::heads::visible_heads(&self.level, culler);
        heads.retain(|pos| !seen.contains(pos));
        heads
    }

    /// The entities the shadow camera sees and the camera's `seen` lacks,
    /// while the shadow pass draws entities (`shadowEntities`; with only
    /// `shadowPlayer` it draws the own body alone, as Iris does).
    fn shadow_entities(
        &self,
        renderer: &ActiveRenderer,
        (view, culler): (&FrameView, Option<&Culler<'_>>),
        (view_scale, drawn): (f32, &DrawnEntities),
        seen: &[i32],
    ) -> Vec<i32> {
        let (Some(switches), Some(culler)) = (renderer.pack_switches(), culler) else {
            return Vec::new();
        };
        if !switches.on(Switch::ShadowEntities) {
            return Vec::new();
        }
        let mut ids = crate::game::entities::visible_entities(
            &self.entities,
            culler,
            (view.partial, view_scale),
            |pos| self.meshes.section_compiled(pos),
            |e| drawn.keeps(e),
        );
        let mut seen = seen.to_vec();
        seen.sort_unstable();
        ids.retain(|id| seen.binary_search(id).is_err());
        ids
    }

    /// `Entity.viewScale`.
    pub(super) fn view_scale(&self, config: &Config) -> f32 {
        self.level_settings
            .view_scale(config.render_distance, config.cull.entity_distance)
    }

    /// Whether `eye` is inside a block that is drawn.
    fn in_drawn_block(&self, eye: glam::DVec3) -> bool {
        let p = eye.floor().as_ivec3();
        self.level
            .block_state(p.x, p.y, p.z)
            .is_some_and(melon_world::block::state_flags::is_drawn)
    }

    /// The camera as a culler: its frustum and what fog hides, without the cave mask.
    fn camera_culler(
        &self,
        renderer: &ActiveRenderer,
        view: &FrameView,
        aspect: f32,
        config: &Config,
    ) -> Culler<'static> {
        let camera = &view.camera;
        let mut cull = config.cull;
        // `frustum.culling=false`: the pack draws past the frustum (waving).
        cull.frustum &= renderer
            .pack_switches()
            .is_none_or(|s| s.on(Switch::FrustumCulling));
        // A spectator inside a block sees past the caves.
        cull.occlusion &= !(view.spectator && self.in_drawn_block(camera.position));
        let culler = Culler::new(
            camera.frustum_with_fov(aspect, camera.fov.max(f32::from(config.fov))),
            None,
            camera.position,
            self.level.height(),
            cull,
        );
        let look = &view.look;
        if look.fog_type != FogType::Atmospheric || look.atmosphere.skybox == Skybox::None {
            culler.with_fog(look.fog.environmental_end)
        } else {
            culler
        }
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
        let view_scale = self.view_scale(config);
        let drawn = self.drawn_entities();
        let camera = &view.camera;
        let min_y = self.level.height().0;
        let culler = self.camera_culler(renderer, view, aspect, config);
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
        let entities = crate::game::entities::visible_entities(
            &self.entities,
            &culler,
            (view.partial, view_scale),
            |pos| self.meshes.section_compiled(pos),
            |e| drawn.keeps(e),
        );
        let leads = crate::game::leads::visible_leads(
            &self.entities,
            &self.level,
            self.joined.session.info.entity_id,
            self.player.rope_hold(config.main_hand),
            &culler,
            (view.partial, view_scale),
        );
        let placed = Placed::visible(&self.level, &self.entity_meshes.signs, &culler);
        let (min, max) = self.player.render_bounds();
        let own_visible = culler.sees_entity(min, max);
        // After the camera's culler, which holds the cave mask.
        let shadow_entities = self.shadow_entities(
            renderer,
            (view, shadow_culler.as_ref()),
            (view_scale, &drawn),
            &entities,
        );
        Culled {
            chunks,
            block_entities,
            shadow_only: ShadowOnly {
                entities: shadow_entities,
                block_entities: shadow_block_entities,
                own_body: shadow_culler.is_some() && Self::own_shadow(renderer, view),
                heads: self.shadow_heads(shadow_culler.as_ref(), &placed.heads),
            },
            entities,
            leads,
            placed,
            own_visible,
        }
    }
}
