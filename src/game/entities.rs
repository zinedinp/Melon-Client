//! The other entities in the world.

use glam::{DVec3, IVec3, Mat4, Vec3};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use super::InWorld;
use super::crystal_beams::Beam;
use super::entity_models::{BackWearer, DrawStyle, PlayerLook, WingsPose};
use super::entity_sprites;
use super::held_items::Held;
use super::invisibility::BodyLook;
use super::shadows::{OWN, ShadowScene};
use super::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_base::gfx::TextureId;
use melon_core::math::angle::Rotation;
use melon_net::play::game::EntityPacket;
use melon_render::{EntityDraw, Glint, MeshId, RenderLayer};
use melon_world::block_tint::TintKind;
use melon_world::culling::Culler;
use melon_world::culling::occlusion::SectionPos;
use melon_world::entity::appearance::ThingFlag;
use melon_world::entity::appearance::{AppearanceFlag, SLEEPING_POS_INDEX};
use melon_world::entity::cape::BackPose;
use melon_world::entity::humanoid::{self, ArmPose, HumanoidParts};
use melon_world::entity::illusion;
use melon_world::entity::item_drop;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::mobs::LayerFlag;
use melon_world::entity::mobs::fox::FoxFlag;
use melon_world::entity::mobs::{self, LayerSpec, MobModel, ModelId, Rig, tnt, villager};
use melon_world::entity::model::{Model, ModelPose};
use melon_world::entity::player::{self as player_model, Arm, AvatarRenderState, PlayerModel};
use melon_world::entity::pose_cache::PoseCache;
use melon_world::entity::tracker::{ClientEntity, Entities};
use melon_world::item_model::HandPose;
use melon_world::item_model::{HeldUse, StackKey};
use melon_world::lightmap::{self, LightmapParams};
use melon_world::player::ArmPoses;
use melon_world::player::hands::{Hand, ItemUse};
use miraculix::cast::Cast;

/// A player to draw: the local one in third person, or another.
pub(super) struct Avatar<'a> {
    /// Its position relative to the draw's origin.
    pub state: AvatarRenderState,
    pub look: PlayerLook<'a>,
    pub main_arm: Arm,
    /// By [`Hand::ALL`]: the stack, and whether it is being used.
    pub hands: [(&'a ItemStack, HeldUse); 2],
    /// By [`ArmorSlot::ALL`].
    pub armor: [&'a ItemStack; 4],
    pub light: [f32; 3],
    pub overlay: f32,
    /// Its wings' angles and cape's swing.
    pub back: BackPose,
    /// Whether its skin is drawn, see-through or left out (`isInvisible`).
    pub body: BodyLook,
}

/// The entities' own meshes beside their models, refilled every frame.
#[derive(Default)]
pub(super) struct EntityMeshes {
    /// Blob shadows under the player and the entities.
    pub(super) shadows: super::shadows::ShadowMeshes,
    /// The leads drawn, one mesh each.
    pub(super) leads: super::leads::LeadMeshes,
    pub(super) fishing: super::fishing::FishingMeshes,
    /// The orbs' and fireballs' camera-facing quads.
    pub(super) sprites: entity_sprites::SpriteMeshes,
    pub(super) beams: super::crystal_beams::BeamMeshes,
    /// The fire on burning entities.
    pub(super) flames: super::flames::FlameMeshes,
    pub(super) paintings: super::paintings::PaintingMeshes,
    pub(super) text_displays: super::text_displays::TextDisplayMeshes,
    /// What the signs say.
    pub(super) signs: super::signs::SignMeshes,
    /// The mobs' part matrices from the frame before, for those standing
    /// still.
    pub(super) poses: PoseCache,
}

impl EntityMeshes {
    /// Frees the meshes not drawn this frame.
    pub(super) fn end_frame(&mut self, renderer: &mut ActiveRenderer) {
        self.shadows.end_frame(renderer);
        self.leads.end_frame(renderer);
        self.fishing.end_frame(renderer);
        self.paintings.end_frame(renderer);
        self.sprites.end_frame(renderer);
        self.beams.end_frame(renderer);
        self.poses.end_frame();
    }

    /// Frees every mesh: the world is left or changes dimension.
    pub(super) fn clear(&mut self, renderer: &mut ActiveRenderer) {
        self.shadows.clear(renderer);
        self.leads.clear(renderer);
        self.fishing.clear(renderer);
        self.sprites.clear(renderer);
        self.beams.clear(renderer);
        self.flames.clear(renderer);
        self.paintings.clear(renderer);
        self.text_displays.clear(renderer);
        self.signs.clear(renderer);
        self.poses.clear();
    }
}

/// What the entity layer draws for: the camera, and the frame's partial tick and light.
#[derive(Clone, Copy)]
pub(super) struct EntityFrame<'a> {
    pub camera: DVec3,
    /// `Camera.yRot` / `xRot`, which billboards turn to.
    pub angles: (f32, f32),
    pub partial: f32,
    pub lightmap: &'a LightmapParams,
}

/// Where one entity's draws go.
#[derive(Clone, Copy)]
pub(super) struct Placed {
    pub origin: IVec3,
    pub layer: RenderLayer,
    pub light: [f32; 3],
}

impl InWorld {
    /// One entity packet.
    pub(super) fn receive_entity(&mut self, packet: EntityPacket) {
        self.on_kinetic_events(&packet);
        let own = self.joined.session.info.entity_id;
        if let EntityPacket::Data { id, values } = &packet
            && *id == own
        {
            self.own_entity_data(values);
            self.own_vitals_data(values);
            return;
        }
        if let EntityPacket::Attributes { id, snapshots, .. } = &packet
            && *id == own
        {
            self.own_attributes(snapshots);
            return;
        }
        if let EntityPacket::Swing { id, hand, swing } = packet
            && id == own
        {
            let mut swing = swing;
            swing.duration = self.mining_effects.swing_duration(swing.duration);
            self.hands.swing.start_if_able(hand, swing);
            return;
        }
        if let EntityPacket::Hurt { id, yaw } = &packet
            && *id == own
        {
            self.body.hurt_dir = *yaw;
        }
        if let EntityPacket::Damage { id, damage } = &packet
            && *id == own
        {
            self.play_own_hurt(*damage);
        }
        if let EntityPacket::Hurt { id, .. } | EntityPacket::Damage { id, .. } = &packet
            && *id == own
        {
            self.body.hurt = melon_world::entity::tracker::HURT_DURATION;
            return;
        }
        let bed = match &packet {
            EntityPacket::Data { id, values } => values
                .iter()
                .any(|(index, _)| *index == SLEEPING_POS_INDEX)
                .then_some(*id),
            _ => None,
        };
        // `ClientLevel.isTickingEntity` decides how a steered vehicle's teleport lands.
        self.entities.update_driven_ticking(&self.level);
        if let EntityPacket::Remove(ids) = &packet {
            self.keep_removed_camera_entity(ids);
        }
        let added = super::tickable_sounds::added_entity(&packet);
        self.entities.apply(packet, own);
        self.post_add_entity_sounds(added);
        if let Some(id) = bed {
            self.entities.lay_in_bed(id, &self.level);
        }
        if let Some((kind, yaw)) = self.entities.take_new_mount() {
            self.mounted(kind, yaw);
        }
        // `handleTeleportEntity`: a steered vehicle that jumped answers.
        let report = self.entities.take_vehicle_report();
        if self.entities.take_seat_jump() {
            self.reseat_after_teleport();
        }
        if report {
            self.send_move_vehicle();
        }
    }

    /// The sound of a damage type's `DamageEffects`, at the player.
    fn play_own_hurt(&mut self, damage: i32) {
        let effects = usize::try_from(damage)
            .ok()
            .and_then(|i| self.joined.session.info.damage_effects.get(i))
            .map_or("hurt", String::as_str);
        let event = match effects {
            "drowning" => "entity.player.hurt_drown",
            "burning" => "entity.player.hurt_on_fire",
            "poking" => "entity.player.hurt_sweet_berry_bush",
            "freezing" => "entity.player.hurt_freeze",
            _ => "entity.player.hurt",
        };
        self.play_own_voice(event);
    }

    /// A sound of the local player's own voice (`LivingEntity.makeSound`:
    /// `getVoicePitch` from the player's random).
    pub(super) fn play_own_voice(&mut self, event: &'static str) {
        let random = &mut self.randoms.player;
        let pitch = (random.next_float() - random.next_float()) * 0.2 + 1.0;
        self.play_as_player(melon_audio::SoundInstance::of(event).pitch(pitch));
    }

    /// The items flying into hands move on, and their pickup sounds play.
    pub(super) fn tick_pickups(&mut self) {
        let own = self.joined.session.info.entity_id;
        let middle = (self.player.feet() + self.player.tick_eye()) / 2.0;
        let entities = &self.entities;
        let places: Vec<(i32, glam::DVec3)> = entities
            .pickups()
            .iter()
            .filter_map(|p| entities.body_middle(p.taker()).map(|at| (p.taker(), at)))
            .collect();
        self.entities.tick_pickups(|id| {
            if id == own {
                Some(middle)
            } else {
                places.iter().find(|(i, _)| *i == id).map(|&(_, at)| at)
            }
        });
        for sound in self.entities.take_pickup_sounds() {
            // `handleTakeItemEntity`: the listener's random, then `playLocalSound`.
            let random = &mut self.randoms.listener;
            let spread = random.next_float() - random.next_float();
            let (event, volume, pitch) = if sound.orb {
                ("entity.experience_orb.pickup", 0.1, spread * 0.35 + 0.9)
            } else {
                ("entity.item.pickup", 0.2, spread * 1.4 + 2.0)
            };
            let instance = melon_audio::SoundInstance::of(event)
                .on(melon_audio::source::SoundSource::Players)
                .volume(volume)
                .pitch(pitch)
                .at(sound.at.to_array())
                .seeded(self.randoms.level.next_long());
            self.play_local(instance, false);
        }
    }

    /// What the entities played and spawned themselves this tick:
    /// `Warden.tick`'s heartbeat and a rocked boat's splash.
    pub(super) fn play_own_entity_effects(&mut self) {
        for sound in self.entities.take_own_sounds() {
            let source = if sound.neutral {
                melon_audio::source::SoundSource::Neutral
            } else {
                melon_audio::source::SoundSource::Hostile
            };
            let mut instance = melon_audio::SoundInstance::of(sound.event)
                .on(source)
                .at([sound.at.x, sound.at.y, sound.at.z]);
            instance.volume = sound.volume;
            instance.pitch = sound.pitch;
            // `playLocalSound`: seeded from the level's random.
            self.audio
                .push(instance.seeded(self.randoms.level.next_long()));
        }
        let particles = self.entities.take_own_particles();
        self.particles.engine.request_all(particles);
    }

    /// `LivingEntityRenderState.deathTime` of the local player.
    pub(super) fn own_death_time(&self, partial: f32) -> f32 {
        if self.body.death > 0 {
            self.body.death.nearest_as::<f32>() + partial
        } else {
            0.0
        }
    }

    /// Before the frame is drawn: the textures, items and skins the
    /// TODO(perf): runs every frame for every entity: layer lists, texture
    /// and held-item lookups whose answer only changes with equipment, kind
    /// or display. Cache per entity behind a generation counter, or run per
    /// tick.
    pub fn prepare_entities(&self, renderer: &mut ActiveRenderer, assets: &mut WorldResources) {
        assets.held.animate(
            renderer,
            self.clocks.game_time().max(0).wrapping_as::<u64>(),
        );
        if self.faces_shown() {
            for (id, player) in self.listed_players() {
                assets.players.request(id, player.textures.as_deref());
            }
        }
        let mut layers = Vec::new();
        for entity in self.entities.iter().chain(self.spawner_mobs.iter()) {
            self.prepare_entity_textures(renderer, assets, entity, &mut layers);
            self.prepare_entity_models(renderer, assets, entity);
        }
        self.prepare_fishing(renderer, assets);
        self.prepare_heads(renderer, assets);
        let mut own = Vec::new();
        mobs::push_humanoid_armor(EntityKind::Player, false, self.own_armor(), &mut own);
        for layer in &own {
            assets.mobs.prepare_texture(renderer, &layer.texture);
        }
        prepare_wings(renderer, assets, self.own_armor()[1]);
    }

    /// `entity`'s skins and its layers' textures; `layers` is scratch.
    fn prepare_entity_textures(
        &self,
        renderer: &mut ActiveRenderer,
        assets: &mut WorldResources,
        entity: &ClientEntity,
        layers: &mut Vec<LayerSpec>,
    ) {
        if mobs::wears_armor(entity.kind) {
            prepare_wings(renderer, assets, entity.equipment.armor()[1]);
        }
        if entity.kind.is_avatar() {
            match entity.mannequin.as_deref() {
                Some(mannequin) => {
                    if let Some(profile) = &mannequin.profile.profile {
                        assets.players.request_head(profile);
                    }
                    let patch = &mannequin.profile.patch;
                    for id in [&patch.cape, &patch.elytra].into_iter().flatten() {
                        assets.mobs.prepare_texture(renderer, id);
                    }
                }
                None => assets
                    .players
                    .request(entity.uuid, self.profile_textures(entity.uuid)),
            }
            layers.clear();
            mobs::equipment_layers(entity, layers);
            for layer in layers.iter() {
                assets.mobs.prepare_texture(renderer, &layer.texture);
            }
        } else {
            layers.clear();
            if !entity.kind.is_block() {
                mobs::layers(entity, 0.0, &|id| assets.mobs.hat(id), layers);
            }
            for layer in layers.iter() {
                assets.mobs.prepare_texture(renderer, &layer.texture);
            }
        }
    }

    /// The items and blocks `entity` holds or shows.
    fn prepare_entity_models(
        &self,
        renderer: &mut ActiveRenderer,
        assets: &mut WorldResources,
        entity: &ClientEntity,
    ) {
        let fishing = entity.kind == EntityKind::Player && self.entities.is_fishing(entity.id);
        for hand in Hand::ALL {
            let stack = entity.equipment.hand(hand);
            assets.prepare_held(renderer, stack, false);
            if entity.appearance.using_hand() == Some(hand) {
                assets.prepare_held(renderer, stack, true);
            }
            let held = remote_held_use(entity, hand, false, fishing);
            if held == HeldUse::Cast {
                assets.prepare_held(renderer, stack, held);
            }
        }
        if entity.kind == EntityKind::Item {
            assets.prepare_held(renderer, &entity.item, false);
        }
        if let Some(stack) = entity_sprites::shown_item(entity) {
            assets.prepare_held(renderer, &*stack, false);
        }
        match entity.kind {
            EntityKind::ExperienceOrb => {
                assets
                    .mobs
                    .prepare_texture(renderer, entity_sprites::ORB_TEXTURE);
            }
            EntityKind::DragonFireball => {
                assets
                    .mobs
                    .prepare_texture(renderer, entity_sprites::DRAGON_FIREBALL_TEXTURE);
            }
            EntityKind::EndCrystal | EntityKind::EnderDragon => {
                assets
                    .mobs
                    .prepare_texture(renderer, melon_world::entity::crystal_beam::TEXTURE);
            }
            EntityKind::Minecart => {
                if let Some((state, _)) = minecart_block(entity) {
                    self.prepare_block(renderer, assets, entity, state);
                }
            }
            EntityKind::Painting => {
                use melon_world::entity::painting;
                if let Some(variant) = painting::variant(entity.appearance.thing.variant) {
                    assets
                        .mobs
                        .prepare_texture(renderer, &painting::front_texture(variant));
                    assets
                        .mobs
                        .prepare_texture(renderer, painting::BACK_TEXTURE);
                }
            }
            EntityKind::SulfurCube => {
                if let Some(state) = mobs::sulfur_cube::swallowed_block(entity) {
                    self.prepare_block(renderer, assets, entity, state);
                }
            }
            _ => {}
        }
        if entity.kind.is_item_frame() {
            for model in FRAME_MODELS {
                assets.held.prepare_block(renderer, model);
            }
            assets.prepare_held(renderer, &entity.item, false);
        }
        if let Some(display) = entity.display.as_deref() {
            match entity.kind {
                EntityKind::ItemDisplay => assets.prepare_held(renderer, &display.item, false),
                EntityKind::BlockDisplay if display.block_state != 0 => {
                    self.prepare_block(renderer, assets, entity, display.block_state);
                }
                _ => {}
            }
        }
        if let Some(model) = mobs::cow::mushroom_model(entity) {
            assets.held.prepare_block(renderer, model);
        }
        if let Some(state) = shown_block(entity) {
            self.prepare_block(renderer, assets, entity, state);
        }
        if entity.kind == EntityKind::SnowGolem
            && entity.appearance.flags.on(AppearanceFlag::Pumpkin)
        {
            assets.held.prepare_block(renderer, mobs::snow_golem::HEAD);
        }
        if entity.kind == EntityKind::IronGolem && entity.golem_pose(0.0).offer_flower > 0 {
            assets
                .held
                .prepare_block(renderer, mobs::golem::FLOWER_MODEL);
        }
    }

    /// Block state `state`'s mesh, tinted where `entity` is.
    fn prepare_block(
        &self,
        renderer: &mut ActiveRenderer,
        assets: &mut WorldResources,
        entity: &ClientEntity,
        state: u16,
    ) {
        let models = assets.models.clone();
        let at = block_at(entity);
        assets.blocks.prepare(renderer, &models, state, |kind| {
            self.level.tint_at(kind, at)
        });
    }

    /// The own armor, by [`ArmorSlot::ALL`] (`InventoryMenu`'s slots 5-8).
    pub(super) fn own_armor(&self) -> [&ItemStack; 4] {
        let slots = &self.inventory.slots()[melon_world::inventory::ARMOR_SLOTS];
        std::array::from_fn(|i| &*slots[i])
    }

    /// What a shadow's light reads: the time of day's darkening and the
    /// dimension's ambient light.
    pub(super) fn shadow_light(&self) -> melon_world::shadow::ShadowLight {
        melon_world::shadow::ShadowLight {
            sky_light_level: self.effects.sky_light_level(),
            ambient: self.level_info.dimension_type.ambient_light,
        }
    }

    /// `EntityRenderer.getPackedLightCoords`.
    pub(super) fn light_at_eye(&self, eye: Vec3, glow: u8, params: &LightmapParams) -> [f32; 3] {
        let [block, sky] = self.levels_at_eye(eye, glow);
        lightmap::sample_lit(block, sky, params)
    }

    /// [`Self::light_at_eye`]'s block and sky levels, `0..15`.
    pub(super) fn levels_at_eye(&self, eye: Vec3, glow: u8) -> [u8; 2] {
        let at = eye.floor().as_ivec3();
        let (block, sky) = self.level.light_at(at.x, at.y, at.z);
        [block.max(glow), sky]
    }

    /// Another player or a mannequin; whether it is a spectator (drawn as a head alone).
    fn submit_remote_avatar(
        &self,
        assets: &WorldResources,
        entity: &ClientEntity,
        placed: Placed,
        partial: f32,
        out: &mut Vec<EntityDraw>,
    ) -> bool {
        let origin = placed.origin;
        let spectator = entity.kind == EntityKind::Player
            && self
                .players
                .get(&entity.uuid)
                .is_some_and(|p| p.game_mode.is_spectator());
        // `AvatarRenderer.isEntityUpsideDown`: a player by its
        // profile's name, a mannequin by its custom name.
        let upside_down = match &entity.mannequin {
            Some(_) => entity.custom_name.as_deref().is_some_and(|name| {
                AvatarRenderState::wants_upside_down(&name.plain_text(), entity.appearance.shown)
            }),
            None => self.players.get(&entity.uuid).is_some_and(|p| {
                AvatarRenderState::wants_upside_down(&p.name, entity.appearance.shown)
            }),
        };
        let mut look = match &entity.mannequin {
            Some(mannequin) => assets.players.for_avatar(&mannequin.profile),
            None => assets.players.for_profile(entity.uuid),
        };
        // `PlayerSkin.with(patch)`: a patched cape or elytra is an asset texture.
        if let Some(patch) = entity.mannequin.as_deref().map(|m| &m.profile.patch) {
            if let Some(cape) = patch.cape.as_deref() {
                look.cape.cape = assets.mobs.texture(cape);
            }
            if let Some(elytra) = patch.elytra.as_deref() {
                look.cape.elytra = assets.mobs.texture(elytra);
            }
        }
        let mut avatar = remote_avatar(
            entity,
            look,
            placed,
            partial,
            spectator,
            upside_down,
            self.entities.is_fishing(entity.id),
        );
        avatar.body = self.body_look(entity);
        submit_avatar(assets, &avatar, origin, RenderLayer::Entities, out);
        spectator
    }

    /// [`Self::submit_other`], or for an invisible illusioner once at each of its images,
    /// wobbling (`IllusionerRenderer.submit`).
    fn submit_images(
        (meshes, level): (&mut EntityMeshes, &melon_world::level::Level),
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        (entity, beam, body): (&ClientEntity, Option<Beam>, BodyLook),
        (placed, frame): (Placed, EntityFrame<'_>),
        out: &mut Vec<EntityDraw>,
    ) {
        let Some(offsets) = entity.illusion_offsets(frame.partial) else {
            let shown = (entity, beam, body);
            Self::submit_other(
                (meshes, level),
                renderer,
                assets,
                shown,
                (placed, frame),
                out,
            );
            return;
        };
        let age = entity.age_in_ticks(frame.partial);
        for (i, offset) in offsets.into_iter().enumerate() {
            let image = out.len();
            let shown = (entity, beam, body);
            Self::submit_other(
                (meshes, level),
                renderer,
                assets,
                shown,
                (placed, frame),
                out,
            );
            let shift = (offset + illusion::wobble(i, age)).as_vec3();
            for draw in &mut out[image..] {
                draw.model = Mat4::from_translation(shift) * draw.model;
            }
        }
    }

    /// A mob, sprite, block, item or minecart, with what it carries.
    pub(super) fn submit_other(
        (meshes, level): (&mut EntityMeshes, &melon_world::level::Level),
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        (entity, beam, body): (&ClientEntity, Option<Beam>, BodyLook),
        (placed, frame): (Placed, EntityFrame<'_>),
        out: &mut Vec<EntityDraw>,
    ) {
        let partial = frame.partial;
        let light = placed.light;
        let at = block_at(entity);
        if entity.kind.is_sprite() {
            entity_sprites::submit(
                &mut meshes.sprites,
                renderer,
                assets,
                entity,
                placed,
                frame,
                out,
            );
        } else if entity.kind.is_block() {
            submit_block_entity(
                assets,
                entity,
                placed,
                partial,
                |kind| level.tint_at(kind, at),
                out,
            );
        } else if entity.kind == EntityKind::Item {
            submit_item_entity(assets, entity, placed, partial, out);
        } else {
            submit_mob(
                assets,
                &mut meshes.poses,
                (entity, body),
                placed,
                partial,
                |kind| level.tint_at(kind, at),
                out,
            );
            if entity.kind == EntityKind::Minecart {
                submit_minecart_block(
                    assets,
                    entity,
                    placed,
                    partial,
                    |kind| level.tint_at(kind, at),
                    out,
                );
            }
            if entity.kind == EntityKind::SulfurCube {
                submit_swallowed_block(
                    assets,
                    &mut meshes.poses,
                    entity,
                    placed,
                    partial,
                    |kind| level.tint_at(kind, at),
                    out,
                );
            }
            if let Some(beam) = beam {
                meshes
                    .beams
                    .draw(renderer, assets, entity.id, beam, light, out);
            }
        }
    }

    /// A display, an item frame or a painting, drawn, identified and marked
    /// glowing; whether entity `id` is one.
    fn submit_fixture(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        (id, frame): (i32, EntityFrame<'_>),
        out: &mut Vec<EntityDraw>,
        glowing: &mut Vec<(usize, [u8; 3])>,
    ) -> bool {
        let Some(entity) = self.entities.get(id) else {
            return false;
        };
        let partial = frame.partial;
        let params = frame.lightmap;
        let first = out.len();
        let outline = self.outline_color(entity);
        let shadows = ShadowScene {
            level: &self.level,
            light: self.shadow_light(),
            texture: assets.shadow,
            camera: frame.camera.as_vec3(),
        };
        if entity.kind.is_display() {
            self.submit_display(assets, entity, frame, out);
            let levels = self.levels_at_eye(entity.eye(partial), 0);
            identify(&mut out[first..], entity, levels);
            mark_glowing(glowing, first..out.len(), outline);
            if let Some(state) = entity.display.as_deref()
                && !entity.appearance.invisible()
            {
                let tick = entity.age_in_ticks(0.0).saturating_as::<i32>();
                self.entity_meshes.shadows.draw(
                    renderer,
                    shadows,
                    entity.id,
                    entity.pos(partial).as_vec3(),
                    state.shadow(tick, partial),
                    out,
                );
            }
            return true;
        }
        if entity.kind.is_item_frame() {
            self.submit_item_frame(assets, entity, partial, params, out);
            let levels = self.levels_at_eye(entity.pos(partial).as_vec3(), 0);
            identify(&mut out[first..], entity, levels);
            mark_glowing(glowing, first..out.len(), outline);
            return true;
        }
        if entity.kind == EntityKind::Painting {
            self.entity_meshes
                .paintings
                .draw(renderer, assets, &self.level, entity, out);
            let levels = self.levels_at_eye(entity.pos(partial).as_vec3(), 0);
            identify(&mut out[first..], entity, levels);
            mark_glowing(glowing, first..out.len(), outline);
            return true;
        }
        false
    }

    /// The draws and shadows of the entities in `visible`.
    pub(super) fn entity_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        visible: &[i32],
        frame: EntityFrame<'_>,
        out: &mut Vec<EntityDraw>,
        glowing: &mut Vec<(usize, [u8; 3])>,
    ) {
        let params = frame.lightmap;
        let shadow_light = self.shadow_light();
        for &id in visible {
            // `LevelRenderer`: a frozen entity's partial tick is 1.
            let partial = if self.entities.is_frozen(id) {
                1.0
            } else {
                frame.partial
            };
            let frame = EntityFrame { partial, ..frame };
            if self.submit_fixture(renderer, assets, (id, frame), out, glowing) {
                continue;
            }
            let Some(entity) = self.entities.get(id) else {
                continue;
            };
            let first = out.len();
            let outline = self.outline_color(entity);
            if matches!(
                entity.kind,
                EntityKind::LeashKnot | EntityKind::FishingBobber
            ) {
                continue;
            }
            let glow = mobs::block_glow(entity);
            let levels = if entity.kind == EntityKind::ExperienceOrb {
                // `ExperienceOrbRenderer.getBlockLightLevel`: the block's + 7.
                let [block, sky] = self.levels_at_eye(entity.eye(partial), 0);
                [(block + 7).min(15), sky]
            } else {
                self.levels_at_eye(entity.eye(partial), glow)
            };
            let light = lightmap::sample_lit(levels[0], levels[1], params);
            let at = entity.pos(partial);
            let origin = at.floor().as_ivec3();
            let feet = at.as_vec3();
            let placed = Placed {
                origin,
                layer: RenderLayer::Entities,
                light,
            };
            if entity.kind.is_avatar() {
                if self.submit_remote_avatar(assets, entity, placed, partial, out) {
                    identify(&mut out[first..], entity, levels);
                    mark_glowing(glowing, first..out.len(), outline);
                    continue;
                }
            } else {
                let beam = self.crystal_beam(entity, partial);
                let body = self.body_look(entity);
                Self::submit_images(
                    (&mut self.entity_meshes, &self.level),
                    renderer,
                    assets,
                    (entity, beam, body),
                    (placed, frame),
                    out,
                );
            }
            // `EntityRenderDispatcher.submit`: the fire after the entity,
            // at its light (block light 15 while it burns).
            if mobs::burns(entity) {
                let burning = super::flames::Burning {
                    size: entity.size(),
                    feet: from_block(entity.pos(partial), origin),
                    origin,
                    camera_yaw: frame.angles.0,
                    light,
                };
                self.entity_meshes
                    .flames
                    .draw(renderer, assets, &burning, out);
            }
            identify(&mut out[first..], entity, levels);
            mark_glowing(glowing, first..out.len(), outline);
            // `extractShadow`: none for an invisible entity, even one whose
            // armor still shows.
            if !entity.appearance.invisible() {
                let shadows = ShadowScene {
                    level: &self.level,
                    light: shadow_light,
                    texture: assets.shadow,
                    camera: frame.camera.as_vec3(),
                };
                self.entity_meshes.shadows.draw(
                    renderer,
                    shadows,
                    entity.id,
                    feet,
                    (mobs::shadow_radius(entity), mobs::shadow_strength(entity)),
                    out,
                );
            }
        }
    }

    /// The crystal beam `entity` casts, if any. An end crystal's runs from its
    /// target to itself (`EndCrystalRenderer.submit`), a dragon's from itself
    /// to the crystal healing it (`EnderDragonRenderer`).
    fn crystal_beam(&self, entity: &ClientEntity, partial: f32) -> Option<Beam> {
        use melon_world::entity::mobs::projectile::crystal_y;
        let at = entity.pos(partial);
        match entity.kind {
            EntityKind::EndCrystal => {
                let [x, y, z] = entity.appearance.thing.beam_target?;
                let target = DVec3::new(f64::from(x), f64::from(y), f64::from(z)) + 0.5;
                let age = entity.age_in_ticks(partial);
                let mut delta = (at - target).as_vec3();
                delta.y += crystal_y(age);
                Some(Beam {
                    from: target,
                    delta,
                    time_in_ticks: age,
                })
            }
            EntityKind::EnderDragon => {
                let crystal = self.entities.get(entity.nearest_crystal?)?;
                let age = crystal.age_in_ticks(partial);
                let mut delta = (crystal.pos(partial) - at).as_vec3();
                delta.y += crystal_y(age);
                Some(Beam {
                    from: at,
                    delta,
                    time_in_ticks: entity.age_in_ticks(partial),
                })
            }
            _ => None,
        }
    }

    /// A display entity's model (`DisplayRenderer`).
    fn submit_display(
        &self,
        assets: &WorldResources,
        entity: &ClientEntity,
        frame: EntityFrame<'_>,
        out: &mut Vec<EntityDraw>,
    ) {
        use melon_world::entity::display;
        let EntityFrame {
            angles: view,
            partial,
            lightmap: params,
            ..
        } = frame;
        let Some(state) = entity.display.as_deref() else {
            return;
        };
        let at = entity.pos(partial);
        let origin = at.floor().as_ivec3();
        let feet = at.as_vec3();
        let tick = entity.age_in_ticks(0.0).saturating_as::<i32>();
        let facing = display::orientation(
            state.billboard,
            (entity.yaw_degrees(partial), entity.pitch_degrees(partial)),
            view,
        );
        let model = Mat4::from_translation(from_block(at, origin))
            * Mat4::from_quat(facing)
            * state.transform(tick, partial).matrix();
        let light = match state.light_override() {
            Some((block, sky)) => lightmap::sample_lit(block, sky, params),
            None => self.light_at_eye(feet + Vec3::Y * state.height * 0.5, 0, params),
        };
        let placed = Placed {
            origin,
            layer: RenderLayer::Entities,
            light,
        };
        match entity.kind {
            EntityKind::ItemDisplay => {
                let pose = HandPose::from_display_context(state.item_context);
                submit_item(
                    assets,
                    &state.item,
                    pose,
                    false,
                    model * Mat4::from_rotation_y(std::f32::consts::PI),
                    placed,
                    out,
                );
            }
            EntityKind::BlockDisplay if state.block_state != 0 => {
                let at = block_at(entity);
                if let Some(mesh) = assets
                    .blocks
                    .mesh(state.block_state, |kind| self.level.tint_at(kind, at))
                {
                    out.push(EntityDraw {
                        item: "",
                        pack: melon_render::PackId::None,
                        scroll: None,
                        alpha: 1.0,
                        mesh,
                        atlas: assets.atlas,
                        model,
                        origin,
                        layer: RenderLayer::Entities,
                        blend: melon_render::Blending::Opaque,
                        light: Some(light),
                        overlay: 0.0,
                        glint: Glint::None,
                    });
                }
            }
            _ => {}
        }
    }

    /// `ItemFrameRenderer`.
    fn submit_item_frame(
        &self,
        assets: &WorldResources,
        entity: &ClientEntity,
        partial: f32,
        params: &LightmapParams,
        out: &mut Vec<EntityDraw>,
    ) {
        let at = entity.pos(partial);
        let origin = at.floor().as_ivec3();
        let feet = at.as_vec3();
        let glow = entity.kind == EntityKind::GlowItemFrame;
        let light = if glow {
            self.light_at_eye(feet, 5, params)
        } else {
            self.light_at_eye(feet, 0, params)
        };
        let placed = Placed {
            origin,
            layer: RenderLayer::Entities,
            light,
        };
        let (step, y_rot, x_rot) = match entity.hang {
            0 => (Vec3::NEG_Y, 180.0, 90.0),
            1 => (Vec3::Y, 180.0, -90.0),
            2 => (Vec3::NEG_Z, 0.0, 0.0),
            4 => (Vec3::NEG_X, 90.0, 0.0),
            5 => (Vec3::X, -90.0, 0.0),
            _ => (Vec3::Z, 180.0, 0.0),
        };
        let base = Mat4::from_translation(from_block(at, origin) + step * 0.46875)
            * Mat4::rot_x_deg(x_rot)
            * Mat4::rot_y_deg(y_rot);
        let map = entity.item.item.registry_key == "filled_map";
        let model = FRAME_MODELS[usize::from(glow) * 2 + usize::from(map)];
        let frame = assets.held.block(model);
        for (mesh, atlas, translucent) in frame.filter(|_| !entity.appearance.invisible()) {
            out.push(EntityDraw {
                item: "",
                pack: melon_render::PackId::None,
                scroll: None,
                alpha: 1.0,
                mesh,
                atlas,
                model: base,
                origin,
                layer: RenderLayer::Entities,
                blend: melon_render::Blending::of(translucent),
                light: Some(light),
                overlay: 0.0,
                glint: Glint::None,
            });
        }
        if entity.item.is_empty() {
            return;
        }
        let depth = if entity.appearance.invisible() {
            0.5
        } else {
            0.4375
        };
        let turn = (entity.frame_turn % 8).nearest_as::<f32>() * 45.0;
        let at = base
            * Mat4::from_translation(Vec3::new(0.0, 0.0, depth))
            * Mat4::rot_z_deg(turn)
            * Mat4::from_scale(Vec3::splat(0.5));
        let item_light = if glow {
            self.light_at_eye(feet, 15, params)
        } else {
            light
        };
        submit_item(
            assets,
            &entity.item,
            HandPose::Fixed,
            false,
            at,
            Placed {
                light: item_light,
                ..placed
            },
            out,
        );
    }

    /// `Entity.getTeamColor` of a glowing entity.
    fn outline_color(
        &self,
        entity: &melon_world::entity::tracker::ClientEntity,
    ) -> Option<[u8; 3]> {
        if !self.appears_glowing(entity) {
            return None;
        }
        // The UUID as text on the stack: no string a frame per glowing entity.
        let mut uuid_text = [0u8; uuid::fmt::Hyphenated::LENGTH];
        let holder: &str = match self.players.get(&entity.uuid) {
            Some(player) if entity.kind == EntityKind::Player => &player.name,
            _ => entity.uuid.hyphenated().encode_lower(&mut uuid_text),
        };
        Some(self.team_color(holder))
    }

    /// `Entity.getTeamColor` of the glowing local player.
    fn own_outline_color(&self) -> Option<[u8; 3]> {
        if !self.effects.glowing() {
            return None;
        }
        let name = self.players.get(&self.uuid).map_or("", |p| &*p.name);
        Some(self.team_color(name))
    }

    /// The colour of the score holder `holder`'s team, white without one.
    fn team_color(&self, holder: &str) -> [u8; 3] {
        self.scoreboard
            .team_of(holder)
            .and_then(|(_, team)| team.look.color)
            .map_or([255, 255, 255], |c| {
                c.named()
                    .rgb()
                    .map(|v| (v * 255.0).round().saturating_as::<u8>())
            })
    }

    /// The items flying into hands (`ItemPickupParticle`).
    pub(super) fn pickup_draws(
        &self,
        assets: &WorldResources,
        partial: f32,
        params: &LightmapParams,
        out: &mut Vec<EntityDraw>,
    ) {
        for pickup in self.entities.pickups() {
            let at = pickup.position(partial);
            let placed = Placed {
                origin: at.as_vec3().floor().as_ivec3(),
                layer: RenderLayer::Entities,
                light: self.light_at_eye(at.as_vec3() + Vec3::Y * 0.2125, 0, params),
            };
            submit_dropped(
                assets,
                &pickup.stack,
                at,
                pickup.age,
                pickup.bob_offs,
                placed,
                out,
            );
        }
    }

    /// The own player in third person: its body, armor, items and shadow, the first three
    /// marked `glowing` while it glows.
    pub(super) fn own_avatar_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        (state, main_arm): (AvatarRenderState, Arm),
        frame: EntityFrame<'_>,
        (out, glowing): (&mut Vec<EntityDraw>, &mut Vec<(usize, [u8; 3])>),
    ) {
        let levels = self.levels_at_eye(self.player.tick_eye().as_vec3(), 0);
        let light = lightmap::sample_lit(levels[0], levels[1], frame.lightmap);
        let mut state = state;
        let swim = state.humanoid.swim_amount;
        state.humanoid.spear = self.own_spear_pose(main_arm, self.partial_tick(), swim);
        let at = self.player.pos();
        let origin = at.floor().as_ivec3();
        let feet = at.as_vec3();
        state.position = from_block(at, origin);
        let hands = Hand::ALL.map(|hand| {
            let stack = self.hand_stack(hand);
            (
                stack,
                self.held_use(hand, stack, self.hands.using_in(hand).is_some()),
            )
        });
        let spectator = state.spectator;
        let back = self.own_back_pose(&state);
        let avatar = Avatar {
            state,
            look: assets.players.for_profile(self.uuid),
            main_arm,
            hands,
            armor: self.own_armor(),
            light,
            overlay: mobs::hurt_overlay(self.body.hurt > 0 || self.body.death > 0),
            back,
            body: self.own_body_look(),
        };
        let first = out.len();
        submit_avatar(assets, &avatar, origin, RenderLayer::Entities, out);
        for draw in &mut out[first..] {
            draw.pack = melon_render::PackId::Entity {
                kind: "player",
                light: levels,
                own: true,
            };
        }
        mark_glowing(glowing, first..out.len(), self.own_outline_color());
        // Its fire, at block light 15.
        if !spectator && self.effects.on_fire() {
            let (min, max) = self.player.render_bounds();
            let burning = super::flames::Burning {
                size: (
                    (max.x - min.x).nearest_as::<f32>(),
                    (max.y - min.y).nearest_as::<f32>(),
                ),
                feet: from_block(at, origin),
                origin,
                camera_yaw: frame.angles.0,
                light: lightmap::sample_lit(15, levels[1], frame.lightmap),
            };
            let fire = out.len();
            self.entity_meshes
                .flames
                .draw(renderer, assets, &burning, out);
            for draw in &mut out[fire..] {
                draw.pack = melon_render::PackId::Entity {
                    kind: "player",
                    light: [15, levels[1]],
                    own: true,
                };
            }
        }
        // `extractShadow`: none while invisible.
        if !spectator && !self.effects.invisible() {
            // `LivingEntityRenderer.getShadowRadius`: times the `scale`
            // attribute.
            let scene = ShadowScene {
                level: &self.level,
                light: self.shadow_light(),
                texture: assets.shadow,
                camera: frame.camera.as_vec3(),
            };
            self.entity_meshes.shadows.draw(
                renderer,
                scene,
                OWN,
                feet,
                (
                    melon_world::shadow::PLAYER_RADIUS * self.player.scale().nearest_as::<f32>(),
                    1.0,
                ),
                out,
            );
        }
    }
}

/// `LivingEntityRenderer`.
pub(super) fn shows_when_invisible(entity: &melon_world::entity::tracker::ClientEntity) -> bool {
    !entity.appearance.invisible() || mobs::shows_when_invisible(entity)
}

/// `point` from the block `origin`, worked out in doubles: a model
/// placed a million blocks out is as exact as one at the origin.
#[inline]
pub(super) fn from_block(point: DVec3, origin: IVec3) -> Vec3 {
    (point - origin.as_dvec3()).as_vec3()
}

/// The tracked entities Melon draws (`drawn`) that the camera can see, by id.
pub(super) fn visible_entities(
    entities: &Entities,
    culler: &Culler,
    (partial, view_scale): (f32, f32),
    compiled: impl Fn(SectionPos) -> bool,
    drawn: impl Fn(&ClientEntity) -> bool,
) -> Vec<i32> {
    entities
        .iter()
        .filter(|e| e.kind != EntityKind::Other && drawn(e))
        .filter(|e| {
            let (mut min, mut max) = e.bounds(partial);
            // `IllusionerRenderer.getBoundingBoxForCulling`: wide enough for its images.
            if e.kind == EntityKind::Illusioner {
                let images = DVec3::new(3.0, 0.0, 3.0);
                (min, max) = (min - images, max + images);
            }
            e.in_draw_range(culler.eye(), partial, view_scale)
                && (!e.affected_by_culling() || culler.sees_entity(min, max))
                && culler.in_compiled_section(min, max, &compiled)
        })
        .map(|e| e.id)
        .collect()
}

/// Another player as the tracker knows it.
fn remote_avatar<'a>(
    entity: &'a ClientEntity,
    look: PlayerLook<'a>,
    placed: Placed,
    partial: f32,
    spectator: bool,
    upside_down: bool,
    fishing: bool,
) -> Avatar<'a> {
    let input = mobs::pose_input(entity, partial);
    let main_arm = entity.appearance.main_arm(EntityKind::Player);
    let mut humanoid = input.humanoid;
    let using = entity.appearance.using_hand();
    let pose = |hand: Hand| {
        let stack = entity.equipment.hand(hand);
        if stack.is_empty() {
            return ArmPose::Empty;
        }
        if using == Some(hand)
            && let Some(item_use) = ItemUse::of(stack)
        {
            return item_use.animation.arm_pose();
        }
        if mobs::uses_spear_pose(stack, hand.arm(main_arm), humanoid.swing) {
            return ArmPose::Spear;
        }
        ArmPose::Item
    };
    let arms = ArmPoses::new(main_arm, pose(Hand::Main), pose(Hand::Off));
    humanoid.right_arm_pose = arms.right;
    humanoid.left_arm_pose = arms.left;
    let mut state = AvatarRenderState {
        humanoid,
        position: from_block(entity.pos(partial), placed.origin),
        body_yaw: input.living.body_rot,
        spectator,
        shown: entity.appearance.shown,
        death_time: input.living.death_time,
        swim: input.living.swim,
        lying: input.living.lying,
        upside_down: None,
        flight: input.living.flight,
        scale: input.living.scale,
    };
    if upside_down {
        state.turn_upside_down(entity.size().1);
    }
    let back = entity.back_pose(partial, state.body_yaw, state.flight);
    Avatar {
        state,
        back,
        look,
        main_arm,
        hands: Hand::ALL.map(|hand| {
            let stack = entity.equipment.hand(hand);
            (
                stack,
                remote_held_use(entity, hand, using == Some(hand), fishing),
            )
        }),
        armor: entity.equipment.armor(),
        light: placed.light,
        overlay: mobs::overlay(entity, &input.living, partial),
        body: BodyLook::Shown,
    }
}

/// `AvatarRenderer.submit`: the body, then the armor and items in hand.
pub(super) fn submit_avatar(
    assets: &WorldResources,
    avatar: &Avatar,
    origin: IVec3,
    layer: RenderLayer,
    out: &mut Vec<EntityDraw>,
) {
    let player = &avatar.look.model.model;
    let pose = player.pose(&avatar.state);
    let root = PlayerModel::root_transform(&avatar.state);
    let matrices = player.model.part_matrices(&pose, root);
    let placed = Placed {
        origin,
        layer,
        light: avatar.light,
    };
    let overlay_parts = player.overlay_parts();
    let style = DrawStyle {
        texture: avatar.look.texture,
        layer,
        light: Some(avatar.light),
        overlay: avatar.overlay,
        glint: Glint::None,
    };
    // `isBodyVisible`: the skin alone; armor, wings and items still show.
    if avatar.body != BodyLook::Hidden {
        let first = out.len();
        let meshes = &avatar.look.model.meshes;
        meshes.draws_inner(&matrices, origin, style, &overlay_parts, out);
        meshes.draws_overlay(&matrices, origin, style, &overlay_parts, out);
        avatar.body.restyle(&mut out[first..]);
    }
    if avatar.state.spectator {
        return;
    }
    let wearer = (&player.model, &player.humanoid, &pose);
    let mut worn = Vec::new();
    mobs::push_humanoid_armor(EntityKind::Player, false, avatar.armor, &mut worn);
    submit_worn(assets, wearer, root, &worn, placed, out);
    super::heads::submit_worn_head(
        assets,
        avatar.armor[0],
        &super::heads::Wearer {
            model: &player.model,
            pose: &pose,
            head: player.humanoid.head,
            transforms: mobs::custom_head::HeadTransforms::DEFAULT,
            walk_position: avatar.state.humanoid.walk_position,
        },
        root,
        Placed {
            origin,
            layer,
            light: avatar.light,
        },
        out,
    );
    let wearer = BackWearer {
        player,
        pose: &pose,
        root,
        state: &avatar.state,
        back: avatar.back,
        look: avatar.look,
        chest: avatar.armor[1],
    };
    assets
        .players
        .back_draws(&assets.mobs, &wearer, origin, style, out);
    for (hand, (stack, using)) in Hand::ALL.into_iter().zip(avatar.hands) {
        if stack.is_empty() {
            continue;
        }
        let arm = hand.arm(avatar.main_arm);
        let at = player_model::item_in_hand(player.hand_transform(&pose, arm, root), arm)
            * avatar
                .state
                .humanoid
                .spear_item_motion(arm, avatar.main_arm);
        submit_item(
            assets,
            stack,
            HandPose::third_person(arm),
            using,
            at,
            placed,
            out,
        );
    }
}

/// The block an entity shows as one: an enderman's, a falling one.
fn shown_block(entity: &ClientEntity) -> Option<u16> {
    let state = entity.appearance.block_state;
    let shows = match entity.kind {
        EntityKind::Enderman => entity.appearance.carrying(),
        EntityKind::FallingBlock | EntityKind::PrimedTnt => state != 0,
        _ => false,
    };
    shows.then_some(state)
}

/// Where its biome tint is read, stable within a tick so the mesh isn't rebuilt.
fn block_at(entity: &ClientEntity) -> [i32; 3] {
    let at = entity.tick_pos().floor();
    [
        at.x.saturating_as::<i32>(),
        at.y.saturating_as::<i32>(),
        at.z.saturating_as::<i32>(),
    ]
}

/// The draws an entity added: a shader pack knows them by its type
/// (`entityId`) and reads the light `levels` (block, sky) at it.
pub(super) fn identify(draws: &mut [EntityDraw], entity: &ClientEntity, levels: [u8; 2]) {
    for draw in draws {
        draw.pack = melon_render::PackId::Entity {
            kind: entity.ty.resource_name,
            light: levels,
            own: false,
        };
    }
}

/// `FallingBlockRenderer.submit`.
fn submit_block_entity(
    assets: &WorldResources,
    entity: &ClientEntity,
    placed: Placed,
    partial: f32,
    tint: impl FnOnce(TintKind) -> [u8; 3],
    out: &mut Vec<EntityDraw>,
) {
    let Some(state) = shown_block(entity) else {
        return;
    };
    let Some(mesh) = assets.blocks.mesh(state, tint) else {
        return;
    };
    let feet = from_block(entity.pos(partial), placed.origin);
    let (model, overlay) = if entity.kind == EntityKind::PrimedTnt {
        let fuse = entity.fuse_remaining(partial);
        let scale = if fuse < 10.0 {
            1.0 + tnt::swell_amount(fuse)
        } else {
            1.0
        };
        (
            Mat4::from_translation(feet + Vec3::Y * 0.5)
                * Mat4::from_scale(Vec3::splat(scale))
                * Mat4::from_translation(Vec3::splat(-0.5)),
            if tnt::is_lit(fuse) { -1.0 } else { 0.0 },
        )
    } else {
        (
            Mat4::from_translation(feet + Vec3::new(-0.5, 0.0, -0.5)),
            0.0,
        )
    };
    out.push(EntityDraw {
        item: "",
        pack: melon_render::PackId::None,
        scroll: None,
        alpha: 1.0,
        mesh,
        atlas: assets.atlas,
        model,
        origin: placed.origin,
        layer: placed.layer,
        blend: melon_render::Blending::Opaque,
        light: Some(placed.light),
        overlay,
        glint: Glint::None,
    });
}

/// What a minecart carries, and how high.
fn minecart_block(entity: &ClientEntity) -> Option<(u16, i32)> {
    let thing = &entity.appearance.thing;
    mobs::vehicle::minecart_block(
        entity.ty.resource_name,
        thing.display_block,
        thing.display_offset,
        thing.flags.on(ThingFlag::Fuel),
    )
}

/// `AbstractMinecartRenderer.submit`'s contents: the carried block, and
/// a TNT cart's swelling, flashing fuse (`TntMinecartRenderer`).
fn submit_minecart_block(
    assets: &WorldResources,
    entity: &ClientEntity,
    placed: Placed,
    partial: f32,
    tint: impl FnOnce(TintKind) -> [u8; 3],
    out: &mut Vec<EntityDraw>,
) {
    let Some((state, offset)) = minecart_block(entity) else {
        return;
    };
    let Some(mesh) = assets.blocks.mesh(state, tint) else {
        return;
    };
    let mut input = mobs::pose_input(entity, partial);
    input.living.position = from_block(entity.pos(partial), placed.origin);
    let root = mobs::root(entity, &input, partial);
    let is_tnt = entity.ty.resource_name == "tnt_minecart";
    let fuse = if entity.fuse_ticks > -1 {
        entity.fuse_ticks.nearest_as::<f32>() - partial + 1.0
    } else {
        -1.0
    };
    let swell = (is_tnt && fuse > -1.0 && fuse < 10.0).then(|| tnt::swell_amount(fuse));
    out.push(EntityDraw {
        item: "",
        pack: melon_render::PackId::None,
        scroll: None,
        alpha: 1.0,
        mesh,
        atlas: assets.atlas,
        model: mobs::vehicle::minecart_block_matrix(root, offset, swell),
        origin: placed.origin,
        layer: placed.layer,
        blend: melon_render::Blending::Opaque,
        light: Some(placed.light),
        overlay: if is_tnt && tnt::is_lit(fuse) {
            -1.0
        } else {
            0.0
        },
        glint: Glint::None,
    });
}

/// `SulfurCubeInnerLayer`: the block a sulfur cube swallowed, in place of
/// its core, in the model's space (flipped back up, and halved for a
/// baby), flashing white with the fuse.
fn submit_swallowed_block(
    assets: &WorldResources,
    _poses: &mut PoseCache,
    entity: &ClientEntity,
    placed: Placed,
    partial: f32,
    tint: impl FnOnce(TintKind) -> [u8; 3],
    out: &mut Vec<EntityDraw>,
) {
    let Some(state) = mobs::sulfur_cube::swallowed_block(entity) else {
        return;
    };
    let Some(mesh) = assets.blocks.mesh(state, tint) else {
        return;
    };
    let mut input = mobs::pose_input(entity, partial);
    input.living.position = from_block(entity.pos(partial), placed.origin);
    let mut model = mobs::root(entity, &input, partial) * Mat4::rot_x_deg(180.0);
    if entity.appearance.flags.on(AppearanceFlag::Baby) {
        model *= Mat4::from_scale(Vec3::splat(0.5));
    }
    model *= Mat4::from_translation(Vec3::new(-0.5, -0.518, -0.5));
    let fuse = mobs::sulfur_cube::fuse_remaining(entity.fuse_ticks, partial);
    let overlay = if mobs::sulfur_cube::core_flashes(fuse) {
        -1.0
    } else {
        mobs::overlay(entity, &input.living, partial)
    };
    out.push(EntityDraw {
        item: "",
        pack: melon_render::PackId::None,
        scroll: None,
        alpha: 1.0,
        mesh,
        atlas: assets.atlas,
        model,
        origin: placed.origin,
        layer: placed.layer,
        blend: melon_render::Blending::Opaque,
        light: Some(placed.light),
        overlay,
        glint: Glint::None,
    });
}

/// `ItemEntityRenderer.submit`.
fn submit_item_entity(
    assets: &WorldResources,
    entity: &ClientEntity,
    placed: Placed,
    partial: f32,
    out: &mut Vec<EntityDraw>,
) {
    let feet = entity.pos(partial);
    let age = entity.age_in_ticks(partial);
    submit_dropped(
        assets,
        &entity.item,
        feet,
        age,
        entity.bob_offs,
        placed,
        out,
    );
}

/// A dropped `stack` at `feet`, `age` ticks old.
fn submit_dropped(
    assets: &WorldResources,
    stack: &impl StackKey,
    feet: glam::DVec3,
    age: f32,
    bob_offs: f32,
    placed: Placed,
    out: &mut Vec<EntityDraw>,
) {
    let Some(held) = assets.held.held(stack, false) else {
        return;
    };
    let feet = from_block(feet, placed.origin);
    let lift = item_drop::bob(age, bob_offs) - held.ground().0 + 0.0625;
    let base = Mat4::from_translation(feet + Vec3::Y * lift)
        * Mat4::from_rotation_y(item_drop::spin(age, bob_offs));
    submit_held_cluster(
        assets,
        (stack.stack(), stack.foil()),
        held,
        base,
        placed,
        out,
    );
}

/// `ItemEntityRenderer.submitMultipleFromCount`: the stack drawn once per
/// few items, spread a little, from `base`.
pub(super) fn submit_item_cluster(
    assets: &WorldResources,
    stack: &ItemStack,
    base: Mat4,
    placed: Placed,
    out: &mut Vec<EntityDraw>,
) {
    if let Some(held) = assets.held.held(stack, false) {
        let foil = melon_world::glint::has_foil(stack);
        submit_held_cluster(assets, (stack, foil), held, base, placed, out);
    }
}

fn submit_held_cluster(
    assets: &WorldResources,
    (stack, foil): (&ItemStack, bool),
    held: Held<'_>,
    base: Mat4,
    placed: Placed,
    out: &mut Vec<EntityDraw>,
) {
    let seed = i64::from(stack.item.id);
    for offset in item_drop::offsets(stack.item_count, held.ground().1, seed) {
        let at = base * Mat4::from_translation(offset);
        let item = (stack.item.registry_key, foil);
        submit_held(assets, item, held.draws(HandPose::Ground), at, placed, out);
    }
}

/// A mob's layers, and a humanoid's armor and items in hand.
fn submit_mob(
    assets: &WorldResources,
    poses: &mut PoseCache,
    (entity, look): (&ClientEntity, BodyLook),
    placed: Placed,
    partial: f32,
    tint: impl FnOnce(TintKind) -> [u8; 3],
    out: &mut Vec<EntityDraw>,
) {
    let mut layers = Vec::new();
    mobs::layers(entity, partial, &|id| assets.mobs.hat(id), &mut layers);
    let glowing = entity.appearance.glowing();
    let mut input = mobs::pose_input(entity, partial);
    input.living.position = from_block(entity.pos(partial), placed.origin);
    let root = mobs::root(entity, &input, partial);
    let overlay = mobs::overlay(entity, &input.living, partial);
    let mut poses = Some(poses);
    let mut own = Vec::new();
    let mut matrices: &[Option<Mat4>] = &[];
    let mut body = None;
    let mut last: Option<(ModelId, &MobModel, ModelPose)> = None;
    for (index, layer) in layers.iter().enumerate() {
        let (mob, meshes) = assets.mobs.get(layer.model);
        let Some(texture) = assets.mobs.texture(&layer.texture) else {
            continue;
        };
        if last.as_ref().is_none_or(|(id, ..)| *id != layer.model) {
            let pose = if layer.flags.on(LayerFlag::CopyHumanoid) {
                let source = body
                    .as_ref()
                    .map(|(m, p)| (*m, p))
                    .or_else(|| last.as_ref().map(|(_, m, p)| (*m, p)));
                source
                    .and_then(|(from_mob, from_pose)| {
                        let parts = from_mob.humanoid()?;
                        mob.humanoid()?;
                        Some(mobs::pose_worn((&from_mob.model, parts, from_pose), mob))
                    })
                    .unwrap_or_else(|| mob.model.initial_pose())
            } else {
                mob.pose(&input)
            };
            let shared = !layer.flags.on(LayerFlag::CopyHumanoid)
                && last.as_ref().is_some_and(|(_, before, before_pose)| {
                    *before_pose == pose && mob.model.shares_tree(&before.model)
                });
            if !shared {
                matrices = match poses.take() {
                    Some(cache) if !layer.flags.on(LayerFlag::CopyHumanoid) => {
                        cache.matrices(entity.id, layer.model, &mob.model, &pose, root)
                    }
                    _ => {
                        mob.model.part_matrices_into(&pose, root, &mut own);
                        &own
                    }
                };
            }
            if let Some((_, before, before_pose)) = last.replace((layer.model, mob, pose))
                && body.is_none()
            {
                body = Some((before, before_pose));
            }
        }
        let light = if layer.flags.on(LayerFlag::FullBright) {
            layer.tint
        } else {
            tinted(placed.light, layer.tint)
        };
        let layer_look = layer_look(look, layer, index == 0, glowing);
        if layer_look == BodyLook::Hidden {
            continue;
        }
        let first = out.len();
        submit_layer(
            meshes,
            (matrices, texture),
            (layer, entity.kind),
            (placed, light, overlay),
            out,
        );
        layer_look.restyle(&mut out[first..]);
    }
    // `MushroomCowMushroomLayer`: outlined alone on an invisible glowing body.
    let mushrooms = match look {
        BodyLook::Shown => BodyLook::Shown,
        _ => BodyLook::outlined(glowing),
    };
    if mushrooms != BodyLook::Hidden
        && let Some(model) = mobs::cow::mushroom_model(entity)
        && let Some(Rig::Quadruped(parts)) = last.as_ref().map(|(_, mob, _)| &mob.rig)
        && let Some(Some(head)) = matrices.get(parts.head.0)
    {
        let first = out.len();
        submit_mushrooms(assets, model, root, *head, placed, overlay, out);
        mushrooms.restyle(&mut out[first..]);
    }
    if mobs::wears_armor(entity.kind) {
        submit_mob_wings(assets, entity, partial, (root, placed), out);
    }
    let Some((mob, pose)) = body.or(last.map(|(_, mob, pose)| (mob, pose))) else {
        return;
    };
    submit_carried(
        assets,
        entity,
        (mob, &pose, matrices, &input),
        (root, placed, overlay, partial),
        tint,
        out,
    );
}

/// How a mob's `layer` of a body drawn as `look` shows: the model (`body`) as `look` says,
/// the armor and what never checks `isInvisible` always, and of the other layers of an
/// invisible body only what they still outline.
fn layer_look(look: BodyLook, layer: &LayerSpec, body: bool, glowing: bool) -> BodyLook {
    match look {
        BodyLook::Shown => BodyLook::Shown,
        _ if layer.flags.on(LayerFlag::CopyHumanoid)
            || layer.flags.on(LayerFlag::ShownWhenInvisible) =>
        {
            BodyLook::Shown
        }
        _ if body => look,
        _ if layer.flags.on(LayerFlag::OutlinedWhenInvisible) => BodyLook::outlined(glowing),
        _ => BodyLook::Hidden,
    }
}

/// `WingsLayer` of a humanoid mob or an armor stand.
fn submit_mob_wings(
    assets: &WorldResources,
    entity: &ClientEntity,
    partial: f32,
    (root, placed): (Mat4, Placed),
    out: &mut Vec<EntityDraw>,
) {
    let a = &entity.appearance;
    let pose = WingsPose {
        baby: if entity.kind == EntityKind::ArmorStand {
            a.stand_small()
        } else {
            a.flags.on(AppearanceFlag::Baby)
        },
        crouching: a.crouching_pose(),
        rot: entity.elytra_rot(partial),
    };
    assets.players.wings.draws(
        (&assets.mobs, entity.equipment.armor()[1]),
        None,
        pose,
        (root, placed.origin),
        (placed.layer, Some(placed.light)),
        out,
    );
}

/// The chest item's wing textures, loaded.
fn prepare_wings(renderer: &mut ActiveRenderer, assets: &mut WorldResources, chest: &ItemStack) {
    let mut layers = Vec::new();
    melon_world::entity::wings::wing_layers(chest, None, &mut layers);
    for layer in layers {
        if let melon_world::entity::wings::WingTexture::Asset(id) = layer.texture {
            assets.mobs.prepare_texture(renderer, &id);
        }
    }
}

/// A mob layer's draws: its texture and light, the water mask, the glint,
/// and how it blends.
fn submit_layer(
    meshes: &super::entity_models::ModelMeshes,
    (matrices, texture): (&[Option<Mat4>], TextureId),
    (layer, kind): (&LayerSpec, EntityKind),
    (placed, light, overlay): (Placed, [f32; 3], f32),
    out: &mut Vec<EntityDraw>,
) {
    let first = out.len();
    meshes.draws(
        matrices,
        placed.origin,
        DrawStyle {
            texture,
            layer: if layer.flags.on(LayerFlag::WaterMask) {
                RenderLayer::WaterMask
            } else {
                placed.layer
            },
            light: Some(light),
            overlay: match layer.overlay {
                _ if layer.flags.on(LayerFlag::CopyHumanoid) => 0.0,
                Some(own) => own,
                None => overlay,
            },
            // `entitySolidGlint`: a thrown trident's glint is an
            // entity's, over its own texture; worn things the armor's.
            glint: if kind == EntityKind::Trident {
                Glint::entity(layer.flags.on(LayerFlag::Foil), 16)
            } else {
                Glint::armor(layer.flags.on(LayerFlag::Foil))
            },
        },
        out,
    );
    // `entityTranslucent`: lit and sorted with the other entities.
    if layer.flags.on(LayerFlag::Translucent) {
        for draw in &mut out[first..] {
            draw.blend = melon_render::Blending::Translucent;
        }
    }
    if layer.alpha < 1.0 {
        for draw in &mut out[first..] {
            draw.alpha = layer.alpha;
        }
    }
    if let Some(scroll) = layer.scroll {
        for draw in &mut out[first..] {
            draw.scroll = Some(scroll);
            draw.blend = if layer.flags.on(LayerFlag::Additive) {
                melon_render::Blending::Additive
            } else {
                melon_render::Blending::Translucent
            };
        }
    }
}

/// What a mob carries over its layers: a worn head, a held block, a flower
/// or pumpkin, the item in its mouth or hands.
fn submit_carried(
    assets: &WorldResources,
    entity: &ClientEntity,
    (mob, pose, matrices, input): (&MobModel, &ModelPose, &[Option<Mat4>], &mobs::PoseInput),
    (root, placed, overlay, partial): (Mat4, Placed, f32, f32),
    tint: impl FnOnce(TintKind) -> [u8; 3],
    out: &mut Vec<EntityDraw>,
) {
    if let Some((head, transforms)) = mobs::custom_head::custom_head(entity.kind, mob) {
        super::heads::submit_worn_head(
            assets,
            entity.equipment.armor()[0],
            &super::heads::Wearer {
                model: &mob.model,
                pose,
                head,
                transforms,
                walk_position: input.living.walk_position,
            },
            root,
            placed,
            out,
        );
    }
    if entity.kind == EntityKind::Enderman
        && let Some(state) = shown_block(entity)
        && let Some(mesh) = assets.blocks.mesh(state, tint)
    {
        out.push(EntityDraw {
            item: "",
            pack: melon_render::PackId::None,
            scroll: None,
            alpha: 1.0,
            mesh,
            atlas: assets.atlas,
            model: mobs::enderman::carried_block_transform(root),
            origin: placed.origin,
            layer: placed.layer,
            blend: melon_render::Blending::Opaque,
            light: Some(placed.light),
            overlay: 0.0,
            glint: Glint::None,
        });
    }
    if let Rig::Golem(parts) = &mob.rig
        && entity.golem_pose(partial).offer_flower > 0
        && let Some(Some(arm)) = matrices.get(parts.flower_arm().0)
    {
        submit_flower(assets, *arm, placed, out);
    }
    if let Rig::SnowGolem(parts) = &mob.rig
        && entity.appearance.flags.on(AppearanceFlag::Pumpkin)
        && let Some(Some(head)) = matrices.get(parts.head().0)
    {
        submit_pumpkin(assets, *head, placed, overlay, out);
    }
    if submit_mouth_item(assets, entity, (mob, pose, input), (root, placed), out) {
        return;
    }
    let Some(parts) = mob.humanoid() else {
        return;
    };
    if !mobs::shows_held_item(entity) {
        return;
    }
    let outward = if entity.kind.is_skeleton() { 1.0 } else { 0.0 };
    let main_arm = entity.appearance.main_arm(entity.kind);
    for hand in Hand::ALL {
        let stack = entity.equipment.hand(hand);
        if stack.is_empty() {
            continue;
        }
        let arm = hand.arm(main_arm);
        let at = player_model::item_in_hand(
            humanoid::hand_transform(&mob.model, parts, pose, arm, outward, root),
            arm,
        ) * input.humanoid.spear_item_motion(arm, main_arm);
        submit_item(
            assets,
            stack,
            HandPose::third_person(arm),
            false,
            at,
            placed,
            out,
        );
    }
}

/// A dolphin's, fox's or villager's item in its mouth or crossed arms;
/// whether the mob is one of those.
fn submit_mouth_item(
    assets: &WorldResources,
    entity: &ClientEntity,
    (mob, pose, input): (&MobModel, &ModelPose, &mobs::PoseInput),
    (root, placed): (Mat4, Placed),
    out: &mut Vec<EntityDraw>,
) -> bool {
    if entity.kind == EntityKind::Dolphin {
        let stack = entity.equipment.hand(Hand::Main);
        if !stack.is_empty() {
            let at = mobs::mouth_item::dolphin(root, input.living.x_rot);
            submit_item(assets, stack, HandPose::Ground, false, at, placed, out);
        }
        return true;
    }
    if entity.kind == EntityKind::Fox
        && let Rig::Fox(parts) = &mob.rig
    {
        let stack = entity.equipment.hand(Hand::Main);
        if !stack.is_empty() {
            let at = mobs::mouth_item::fox(
                root,
                mobs::mouth_item::FoxMouth {
                    head: mobs::fox::head_blocks(parts, pose),
                    baby: entity.appearance.flags.on(AppearanceFlag::Baby),
                    sleeping: input.fox.flags.on(FoxFlag::Sleeping),
                    head_roll: input.fox.head_roll,
                    y_rot: input.living.y_rot,
                    x_rot: input.living.x_rot,
                },
            );
            submit_item(assets, stack, HandPose::Ground, false, at, placed, out);
        }
        return true;
    }
    if let Rig::Villager(parts) = &mob.rig {
        let stack = entity.equipment.hand(Hand::Main);
        if !stack.is_empty() {
            let potion = entity.kind == EntityKind::Witch && stack.item.id == Item::POTION.id;
            let at = if potion {
                villager::potion_transform(&mob.model, parts, pose, root)
            } else {
                villager::crossed_arms_transform(&mob.model, parts, pose, root)
            };
            submit_item(assets, stack, HandPose::Ground, false, at, placed, out);
        }
        return true;
    }
    false
}

/// `IronGolemFlowerLayer`: a poppy held out in the right arm.
fn submit_flower(assets: &WorldResources, arm: Mat4, placed: Placed, out: &mut Vec<EntityDraw>) {
    let parts: Vec<_> = assets.held.block(mobs::golem::FLOWER_MODEL).collect();
    let model = arm
        * Mat4::from_translation(Vec3::new(-1.1875 + 0.5, 1.0625 + 0.5, -0.9375 + 0.5))
        * Mat4::from_scale(Vec3::splat(0.5))
        * Mat4::rot_x_deg(-90.0);
    for &(mesh, atlas, translucent) in &parts {
        out.push(EntityDraw {
            item: "",
            pack: melon_render::PackId::None,
            scroll: None,
            alpha: 1.0,
            mesh,
            atlas,
            model,
            origin: placed.origin,
            layer: placed.layer,
            blend: melon_render::Blending::of(translucent),
            light: Some(placed.light),
            overlay: 0.0,
            glint: Glint::None,
        });
    }
}

/// `SnowGolemHeadLayer`.
fn submit_pumpkin(
    assets: &WorldResources,
    head: Mat4,
    placed: Placed,
    overlay: f32,
    out: &mut Vec<EntityDraw>,
) {
    let parts: Vec<_> = assets.held.block(mobs::snow_golem::HEAD).collect();
    let model = head
        * Mat4::from_translation(Vec3::new(0.0, -0.34375, 0.0))
        * Mat4::rot_y_deg(180.0)
        * Mat4::from_scale(Vec3::new(0.625, -0.625, -0.625));
    for &(mesh, atlas, translucent) in &parts {
        out.push(EntityDraw {
            item: "",
            pack: melon_render::PackId::None,
            scroll: None,
            alpha: 1.0,
            mesh,
            atlas,
            model,
            origin: placed.origin,
            layer: placed.layer,
            blend: melon_render::Blending::of(translucent),
            light: Some(placed.light),
            overlay,
            glint: Glint::None,
        });
    }
}

/// `MushroomCowMushroomLayer`.
fn submit_mushrooms(
    assets: &WorldResources,
    model: &str,
    root: Mat4,
    head: Mat4,
    placed: Placed,
    overlay: f32,
    out: &mut Vec<EntityDraw>,
) {
    let parts: Vec<_> = assets.held.block(model).collect();
    let flip = Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
    let back = root * Mat4::from_translation(Vec3::new(0.2, -0.35, 0.5));
    let spots = [
        back * Mat4::rot_y_deg(-48.0) * flip,
        back * Mat4::rot_y_deg(42.0)
            * Mat4::from_translation(Vec3::new(0.1, 0.0, -0.6))
            * Mat4::rot_y_deg(-48.0)
            * flip,
        head * Mat4::from_translation(Vec3::new(0.0, -0.7, -0.2)) * Mat4::rot_y_deg(-78.0) * flip,
    ];
    for model in spots {
        for &(mesh, atlas, translucent) in &parts {
            out.push(EntityDraw {
                item: "",
                pack: melon_render::PackId::None,
                scroll: None,
                alpha: 1.0,
                mesh,
                atlas,
                model,
                origin: placed.origin,
                layer: placed.layer,
                blend: melon_render::Blending::of(translucent),
                light: Some(placed.light),
                overlay,
                glint: Glint::None,
            });
        }
    }
}

/// `HumanoidArmorLayer` and every other worn extra layer.
fn submit_worn(
    assets: &WorldResources,
    wearer: (&Model, &HumanoidParts, &ModelPose),
    root: Mat4,
    layers: &[LayerSpec],
    placed: Placed,
    out: &mut Vec<EntityDraw>,
) {
    for layer in layers {
        if !layer.flags.on(LayerFlag::CopyHumanoid) {
            continue;
        }
        let (mob, meshes) = assets.mobs.get(layer.model);
        let Some(texture) = assets.mobs.texture(&layer.texture) else {
            continue;
        };
        let pose = mobs::pose_worn(wearer, mob);
        let matrices = mob.model.part_matrices(&pose, root);
        meshes.draws(
            &matrices,
            placed.origin,
            DrawStyle {
                texture,
                layer: placed.layer,
                light: Some(tinted(placed.light, layer.tint)),
                overlay: 0.0,
                glint: Glint::armor(layer.flags.on(LayerFlag::Foil)),
            },
            out,
        );
    }
}

/// `ItemInHandLayer`: `stack` held in `arm`, placed by `at`.
pub(super) fn submit_item(
    assets: &WorldResources,
    stack: &impl StackKey,
    pose: HandPose,
    using: impl Into<HeldUse>,
    at: Mat4,
    placed: Placed,
    out: &mut Vec<EntityDraw>,
) {
    let parts = assets.held.get(stack, pose, using);
    let item = (stack.stack().item.registry_key, stack.foil());
    submit_held(assets, item, parts, at, placed, out);
}

/// `item`'s draws, with whether it glints.
fn submit_held(
    assets: &WorldResources,
    (item, foil): (&'static str, bool),
    parts: impl Iterator<Item = (MeshId, TextureId, bool)>,
    at: Mat4,
    placed: Placed,
    out: &mut Vec<EntityDraw>,
) {
    for (mesh, atlas, translucent) in parts {
        out.push(EntityDraw {
            item,
            pack: melon_render::PackId::None,
            scroll: None,
            alpha: 1.0,
            mesh,
            atlas,
            model: at,
            origin: placed.origin,
            layer: placed.layer,
            blend: melon_render::Blending::of(translucent),
            light: Some(placed.light),
            overlay: 0.0,
            glint: Glint::entity(foil, assets.held.glint_texels(atlas)),
        });
    }
}

fn tinted(light: [f32; 3], tint: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| light[i] * tint[i])
}

/// An item frame's block models.
const FRAME_MODELS: [&str; 4] = [
    "block/item_frame",
    "block/item_frame_map",
    "block/glow_item_frame",
    "block/glow_item_frame_map",
];

/// Marks the draws `range` as glowing in `colour`, for the entity outline.
fn mark_glowing(
    glowing: &mut Vec<(usize, [u8; 3])>,
    range: std::ops::Range<usize>,
    colour: Option<[u8; 3]>,
) {
    if let Some(colour) = colour {
        glowing.extend(range.map(|i| (i, colour)));
    }
}

/// How the stack in `hand` of another entity is used, as its model sees it.
fn remote_held_use(entity: &ClientEntity, hand: Hand, using: bool, fishing: bool) -> HeldUse {
    if using {
        return HeldUse::Using;
    }
    let rod = |h: Hand| entity.equipment.hand(h).item.registry_key == "fishing_rod";
    if rod(hand)
        && melon_world::entity::fishing::rod_looks_cast(
            fishing,
            hand == Hand::Main,
            rod(Hand::Main),
        )
    {
        HeldUse::Cast
    } else {
        HeldUse::Idle
    }
}
