//! The entity layer: hands or the own body, entities, block entities and
//! everything else drawn as an [`EntityDraw`].

use glam::{IVec3, Mat4};

use super::view::FrameView;
use crate::game::InWorld;
use crate::game::camera::CameraMode;
use crate::game::entity_models::DrawStyle;
use crate::game::hand_render::HandDraw;
use crate::game::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_render::{Blending, EntityDraw, Glint, MeshId, RenderLayer};
use melon_settings::options::Config;
use melon_world::bed;
use melon_world::entity::leash::Lead;
use melon_world::entity::living::Lying;
use melon_world::item_model::HandPose;
use melon_world::player::{ArmPoses, EYE_HEIGHT};
use miraculix::cast::Cast;

/// What the entity layer draws from: the view and what culling left.
pub(super) struct EntityInput<'a> {
    pub view: &'a FrameView,
    pub visible: &'a [i32],
    /// What the shader pack's shadow pass alone draws.
    pub shadow_only: &'a super::cull::ShadowOnly,
    pub leads: Vec<(i32, Lead)>,
    pub placed: super::cull::Placed,
    pub block_entities: [Option<(MeshId, IVec3)>; 2],
    pub own_visible: bool,
    pub aspect: f32,
    pub config: &'a Config,
}

/// The entity layer's draws.
pub(super) struct EntityLayer {
    pub draws: Vec<EntityDraw>,
    /// Glowing entities' draws, by index into `draws`, with their outline colour.
    pub glowing: Vec<(usize, [u8; 3])>,
    /// Entities drawn, the own body included.
    pub drawn: usize,
    /// The draws of [`EntityInput::shadow_only`].
    pub shadow_draws: Vec<EntityDraw>,
}

/// The camera's near plane, for the fishing line's first person end.
fn near_plane(
    camera: &crate::game::camera::Camera,
    fov: f32,
    aspect: f32,
) -> melon_world::entity::fishing::NearPlane {
    melon_world::entity::fishing::NearPlane {
        forward: camera.forward(),
        left: camera.left(),
        up: camera.up(),
        near: melon_world::projection::WORLD_Z_NEAR,
        fov,
        aspect,
    }
}

/// A block entity's baked mesh at `origin`, lit by its vertices.
fn block_entity_draw(
    mesh: melon_render::MeshId,
    origin: glam::IVec3,
    atlas: melon_base::gfx::TextureId,
) -> EntityDraw {
    EntityDraw {
        item: "",
        pack: melon_render::PackId::BlockEntities,
        scroll: None,
        alpha: 1.0,
        mesh,
        atlas,
        model: Mat4::IDENTITY,
        origin,
        layer: RenderLayer::Entities,
        blend: Blending::Opaque,
        light: None,
        overlay: 0.0,
        glint: Glint::None,
    }
}

impl InWorld {
    pub(super) fn entity_layer(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        input: EntityInput<'_>,
    ) -> EntityLayer {
        let EntityInput {
            view,
            visible,
            shadow_only,
            leads,
            placed,
            block_entities,
            own_visible,
            aspect,
            config,
        } = input;
        let camera = &view.camera;
        let (partial, params) = (view.partial, &view.lightmap);
        let main_arm = config.main_hand;
        let frame = view.entity_frame();
        let angles = frame.angles;
        let mut draws = std::mem::take(&mut self.spare_entities);
        draws.clear();
        let mut count = visible.len();

        let own_body = self.shows_own_body();
        // `GameRenderer.renderItemInHand`: in first person, awake, not while the HUD is
        // hidden; whichever entity is the camera.
        let hand = self.camera_mode == CameraMode::FirstPerson && self.player.bed().is_none();
        if hand && !view.spectator && !self.hud_hidden {
            self.hand_draws(assets, view, config, &mut draws);
        }
        let mut glowing = Vec::new();
        if own_body && own_visible {
            count += 1;
            self.own_body_draws(renderer, assets, view, config, (&mut draws, &mut glowing));
        }
        let body_drawn = own_body && own_visible;
        let shadow_draws =
            self.shadow_only_draws(renderer, assets, (view, config), shadow_only, body_drawn);
        self.entity_draws(renderer, assets, visible, frame, &mut draws, &mut glowing);
        self.pickup_draws(assets, partial, params, &mut draws);
        self.head_draws(assets, &placed.heads, params, &mut draws);
        self.sign_draws(&placed.signs, params, &mut draws);
        self.spawner_draws(renderer, assets, &placed.spawners, frame, &mut draws);
        self.lead_draws(renderer, assets, visible, leads, frame, &mut draws);
        self.fishing_draws(
            renderer,
            assets,
            visible,
            &crate::game::fishing::View {
                frame,
                plane: near_plane(camera, f32::from(config.fov), aspect),
            },
            main_arm,
            &mut draws,
        );
        self.text_display_draws(
            visible,
            camera.position.as_vec3(),
            angles,
            partial,
            params,
            &mut draws,
        );
        // `renderDistance * 16`, and `Camera.depthFar`: four render
        // distances, or the cloud range when farther.
        let range = f64::from(config.render_distance) * 16.0;
        let depth_far = (range * 4.0).max(f64::from(config.cloud_range) * 16.0);
        self.border_mesh.draw(
            renderer,
            &self.border,
            (camera.position, range.max(3.0), depth_far),
            assets.forcefield,
            &mut draws,
        );
        self.entity_meshes.end_frame(renderer);
        draws.extend(
            block_entities
                .into_iter()
                .flatten()
                .map(|(mesh, origin)| block_entity_draw(mesh, origin, assets.atlas)),
        );
        self.cracks.draws(
            renderer,
            &self.level,
            &assets.models,
            &assets.destroy_stages,
            &mut draws,
        );
        EntityLayer {
            draws,
            glowing,
            drawn: count,
            shadow_draws,
        }
    }

    /// What a shader pack's shadow pass draws beside the camera's draws:
    /// the own body where the camera doesn't draw it (`body_drawn`: in
    /// first person, or out of its view), and the entities, heads and
    /// moving block entities only the shadow camera sees.
    fn shadow_only_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        (view, config): (&FrameView, &Config),
        shadow_only: &super::cull::ShadowOnly,
        body_drawn: bool,
    ) -> Vec<EntityDraw> {
        let mut out = Vec::new();
        if shadow_only.own_body && !body_drawn && self.own_is_camera() {
            // Shadows draw no outline.
            self.own_body_draws(renderer, assets, view, config, (&mut out, &mut Vec::new()));
        }
        if !shadow_only.entities.is_empty() {
            let mut unseen = Vec::new();
            let frame = view.entity_frame();
            self.entity_draws(
                renderer,
                assets,
                &shadow_only.entities,
                frame,
                &mut out,
                &mut unseen,
            );
        }
        self.head_draws(assets, &shadow_only.heads, &view.lightmap, &mut out);
        out.extend(
            shadow_only
                .block_entities
                .map(|(mesh, origin)| block_entity_draw(mesh, origin, assets.atlas)),
        );
        out
    }

    /// `LevelExtractor`: the camera's own entity is drawn when detached or asleep; the local
    /// player only while it is the camera.
    fn shows_own_body(&self) -> bool {
        self.own_is_camera()
            && (self.camera_mode != CameraMode::FirstPerson || self.player.bed().is_some())
    }

    /// First person: the arms and the items they hold.
    fn hand_draws(
        &self,
        assets: &WorldResources,
        view: &FrameView,
        config: &Config,
        out: &mut Vec<EntityDraw>,
    ) {
        let own = assets.players.for_profile(self.uuid);
        let (skin, body) = (own.texture, own.model);
        let camera = &view.camera;
        let origin = camera.position.floor().as_ivec3();
        let eye = (camera.position - origin.as_dvec3()).as_vec3();
        let hands =
            self.first_person_hands(eye, config.main_hand, config.model_parts, view.partial);
        let first = out.len();
        for draw in hands {
            match draw {
                HandDraw::Arm {
                    arm,
                    matrix,
                    sleeve,
                } => {
                    let model = &body.model;
                    let pose = model.first_person_arm_pose(arm, sleeve);
                    let matrices = model.model.subtree_matrices(&pose, model.arm(arm), matrix);
                    body.meshes.draws(
                        &matrices,
                        origin,
                        DrawStyle::new(skin, RenderLayer::Hand),
                        out,
                    );
                }
                HandDraw::Item {
                    stack,
                    arm,
                    matrix,
                    using,
                } => {
                    let pose = HandPose::first_person(arm);
                    for (mesh, atlas, translucent) in assets.held.get(stack, pose, using) {
                        out.push(EntityDraw {
                            item: stack.item.registry_key,
                            pack: melon_render::PackId::None,
                            scroll: None,
                            alpha: 1.0,
                            mesh,
                            atlas,
                            model: matrix,
                            origin,
                            layer: RenderLayer::Hand,
                            blend: Blending::of(translucent),
                            light: None,
                            overlay: 0.0,
                            glint: Glint::item(
                                melon_world::glint::has_foil(stack),
                                assets.held.glint_texels(atlas),
                            ),
                        });
                    }
                }
            }
        }
        // A shader pack reads the light at the eye as levels.
        let levels = self.levels_at_eye(camera.position.as_vec3(), 0);
        for draw in &mut out[first..] {
            draw.pack = melon_render::PackId::Lit(levels);
        }
    }

    /// The own body, in third person or asleep.
    fn own_body_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        view: &FrameView,
        config: &Config,
        draws: (&mut Vec<EntityDraw>, &mut Vec<(usize, [u8; 3])>),
    ) {
        let (main_arm, partial) = (config.main_hand, view.partial);
        let (arms, swing) = if view.spectator {
            (ArmPoses::default(), None)
        } else {
            (self.arm_poses(main_arm), self.swing_pose(main_arm, partial))
        };
        let mut state = self
            .player
            .avatar_state(arms, swing, view.spectator, config.model_parts);
        state.death_time = self.own_death_time(partial);
        state.lying = self.player.bed().map(|bed| Lying {
            bed: bed::orientation(&self.level, bed),
            eye_height: EYE_HEIGHT * state.scale,
        });
        if self.players.get(&self.uuid).is_some_and(|p| {
            melon_world::entity::player::AvatarRenderState::wants_upside_down(
                &p.name,
                config.model_parts,
            )
        }) {
            state.turn_upside_down(self.player.box_height().nearest_as::<f32>());
        }
        if state.death_time > 0.0 {
            state.humanoid.walk_speed = 0.0;
        }
        self.own_avatar_draws(
            renderer,
            assets,
            (state, main_arm),
            view.entity_frame(),
            draws,
        );
    }
}
