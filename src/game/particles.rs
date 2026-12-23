//! The particles in the world.

use glam::{DVec3, IVec3, Vec3};
use melon_core::util::random::JavaRandom;

use super::InWorld;
use super::camera::Camera;
use super::controls::WorldContext;
use super::particle_meshes::ParticleMeshes;
use super::world_resources::WorldResources;
use crate::game::keys::KeyFlag;
use crate::render::ActiveRenderer;
use melon_net::play::game::EquipmentSlot;
use melon_net::play::game::sound::{Explosion, LevelEvent};
use melon_render::ParticleDraw;
use melon_world::entity::player::Arm;
use melon_world::entity::tracker::{Entities, RocketHolder, hand_holding_rocket};
use melon_world::inventory::{Inventory, OFFHAND_SLOT};
use melon_world::particle::client::{self, entity as own};
use melon_world::particle::firework::Starter;
use melon_world::particle::mesh::View;
use melon_world::particle::server::{LevelParticles, entity_event, level_event};
use melon_world::particle::{EntityBox, Kind, ParticleEngine, Spawn, World};
use melon_world::player::PlayerState;
use miraculix::cast::Cast;
use pumpkin_data::data_component_impl::FireworksImpl;
use pumpkin_data::item_stack::ItemStack;

/// A level event 2001 for a block this client broke itself within this many ticks is its own.
const OWN_BREAK_TICKS: u64 = 20;

/// What the world keeps of its particles.
#[derive(Default)]
pub(super) struct Particles {
    pub engine: ParticleEngine,
    pub meshes: ParticleMeshes,
    /// Blocks broken here lately, and when.
    own_breaks: Vec<([i32; 3], u64)>,
    /// `wasTouchingWater`, for the splash going in.
    was_in_water: bool,
}

/// `getNearestPlayer(pos, distance, false)`: the local player or another.
fn nearest_player(
    entities: &Entities,
    player: &PlayerState,
    own: i32,
    at: DVec3,
    distance: f64,
) -> Option<EntityBox> {
    let others = entities
        .iter()
        .filter(|e| e.ty.resource_name == "player" && e.id != own)
        .map(|e| e.id);
    std::iter::once(own)
        .chain(others)
        .filter_map(|id| entity_box(entities, player, own, id))
        .map(|b| (b.pos.distance_squared(at), b))
        .filter(|(d, _)| *d < distance * distance)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, b)| b)
}

/// The item in an entity's `slot`, the local player's from the inventory.
fn equipment_item(
    entities: &Entities,
    inventory: &Inventory,
    own: i32,
    id: i32,
    slot: EquipmentSlot,
) -> Option<u16> {
    equipped_stack(entities, inventory, own, id, slot).map(|stack| stack.item.id)
}

/// The stack in an entity's `slot`, the local player's from the
/// inventory; `None` when empty.
pub(super) fn equipped_stack<'a>(
    entities: &'a Entities,
    inventory: &'a Inventory,
    own: i32,
    id: i32,
    slot: EquipmentSlot,
) -> Option<&'a ItemStack> {
    use melon_world::inventory::ARMOR_SLOTS;
    let stack = if id == own {
        let armor = |i: usize| inventory.slots().get(ARMOR_SLOTS.start + i).map(|s| &**s);
        match slot {
            EquipmentSlot::MainHand => Some(&**inventory.selected_stack()),
            EquipmentSlot::OffHand => inventory.slots().get(OFFHAND_SLOT).map(|s| &**s),
            EquipmentSlot::Head => armor(0),
            EquipmentSlot::Chest => armor(1),
            EquipmentSlot::Legs => armor(2),
            EquipmentSlot::Feet => armor(3),
            EquipmentSlot::Body | EquipmentSlot::Saddle => None,
        }
    } else {
        entities.get(id).map(|e| e.equipment.get(slot))
    }?;
    (!stack.is_empty()).then_some(stack)
}

/// An entity's box for the particles, the local player's included.
fn entity_box(entities: &Entities, player: &PlayerState, own: i32, id: i32) -> Option<EntityBox> {
    if id == own {
        return Some(EntityBox {
            pos: player.feet(),
            prev: player.feet(),
            width: 0.6,
            height: player.box_height().nearest_as::<f32>(),
            vel: player.velocity(),
            name: "player",
            yaw: player.y_rot(),
            pitch: player.pitch(),
        });
    }
    let entity = entities.get(id)?;
    let (width, height) = entity.size();
    Some(EntityBox {
        pos: entity.tick_pos(),
        prev: entity.prev_tick_pos(),
        width,
        height,
        vel: entity.velocity(),
        name: entity.ty.resource_name,
        yaw: entity.yaw_degrees(1.0),
        pitch: entity.pitch_degrees(1.0),
    })
}

/// `EntityEvent.FIREWORKS_EXPLODE`.
const FIREWORKS_EXPLODE: u8 = 17;

impl InWorld {
    /// Runs `f` with the engine and the world it spawns into.
    fn with_particles<R>(&mut self, f: impl FnOnce(&mut ParticleEngine, &World) -> R) -> R {
        let own = self.joined.session.info.entity_id;
        let (entities, player) = (&self.entities, &self.player);
        let lookup = |id: i32| entity_box(entities, player, own, id);
        let nearest = |at: DVec3, d: f64| nearest_player(entities, player, own, at, d);
        let inventory = &self.inventory;
        let equipment = |id: i32, slot| equipment_item(entities, inventory, own, id, slot);
        let world = World {
            nearest_player: &nearest,
            sky_light: self.effects.sky_light_level(),
            equipment: &equipment,
            scoping_eye: self.scoping_eye(),
            ..World::plain(&self.level, &lookup)
        };
        f(&mut self.particles.engine, &world)
    }

    /// The eyes looking through a spyglass in first person (`isScoping`).
    pub(super) fn scoping_eye(&self) -> Option<DVec3> {
        let using = self.hands.using?;
        let first_person = self.camera_mode == super::camera::CameraMode::FirstPerson;
        let spyglass = self.hand_stack(using.hand).item.registry_key == "spyglass";
        (first_person && spyglass).then(|| self.player.tick_eye())
    }

    /// `ClientboundLevelParticlesPacket`.
    pub(super) fn on_level_particles(&mut self, packet: &LevelParticles) {
        let mut out = Vec::new();
        packet.spawns(self.particles.engine.rng(), &mut out);
        self.particles.engine.request_all(out);
    }

    /// `ClientboundAnimatePacket`: someone wakes up, or sparks.
    pub(super) fn on_animate(&mut self, entity: i32, action: u8) {
        if action == entity_event::animate::WAKE_UP {
            self.wake_up(entity);
            return;
        }
        entity_event::animate(&mut self.particles.engine, entity, action);
    }

    /// `ClientboundEntityEventPacket`'s particles.
    pub(super) fn on_entity_event_particles(&mut self, entity: i32, event: u8) {
        if event == FIREWORKS_EXPLODE {
            self.fireworks_explode(entity);
            return;
        }
        self.with_particles(|engine, world| entity_event::spawn(engine, world, entity, event));
    }

    /// The rockets' tick after the entities moved, the local player being
    /// what a rocket attached to it follows (`getHandHoldingItemAngle` while gliding).
    pub(super) fn tick_rockets(&mut self, main_arm: Arm) {
        let hand = if self.player.gliding() {
            let off: &ItemStack = &self.inventory.slots()[OFFHAND_SLOT];
            let hands = [self.inventory.selected_stack(), off];
            hand_holding_rocket(self.player.y_rot(), main_arm, hands)
        } else {
            DVec3::ZERO
        };
        self.entities.tick_rockets(RocketHolder {
            pos: self.player.feet(),
            velocity: self.player.velocity(),
            hand,
        });
    }

    /// `FireworkRocketEntity.handleEntityEvent(17)`: `ClientLevel.createFireworks`
    /// where the rocket is, along its flight, with its item's explosions;
    /// heard unless the rocket is silent. With none, a puff of smoke.
    fn fireworks_explode(&mut self, id: i32) {
        let Some(rocket) = self.entities.get(id) else {
            return;
        };
        if rocket.kind != melon_world::entity::kind::EntityKind::FireworkRocket {
            return;
        }
        let pos = rocket.tick_pos();
        let explosions = rocket
            .item
            .get_data_component::<FireworksImpl>()
            .map_or_else(Vec::new, |fireworks| fireworks.explosions.clone());
        let audible = !rocket
            .appearance
            .flags
            .on(melon_world::entity::appearance::AppearanceFlag::Silent);
        let vel = rocket.velocity();
        if let Some(starter) = Starter::new(pos, vel, explosions, audible) {
            self.particles.engine.add_fireworks(starter);
            return;
        }
        // The bound is rolled again before every puff.
        let random = &mut self.randoms.level;
        let mut puffs = Vec::new();
        let mut i = 0;
        while i < random.next_int(3) + 2 {
            let aux = DVec3::new(
                random.next_gaussian() * 0.05,
                0.005,
                random.next_gaussian() * 0.05,
            );
            puffs.push(Spawn::simple(Kind::Poof, pos, aux));
            i += 1;
        }
        self.particles.engine.request_all(puffs);
    }

    /// The particles of a level event.
    pub(super) fn level_event_particles(&mut self, event: &LevelEvent) {
        if event.event == level_event::id::DESTROY_BLOCK {
            let tick = self.ticks;
            let own =
                self.particles.own_breaks.iter().any(|(pos, at)| {
                    *pos == event.pos && tick.saturating_sub(*at) <= OWN_BREAK_TICKS
                });
            if own {
                return;
            }
        }
        let (id, pos, data) = (event.event, event.pos, event.data);
        if id == level_event::id::VAULT_ACTIVATE && !self.vault_activation_connections(pos) {
            return;
        }
        self.with_particles(|engine, world| level_event::spawn(engine, world, id, pos, data));
    }

    /// `VaultBlockEntity.Client.emitActivationParticles`' connections, before
    /// its cage particles; `false` without a vault's block entity at `pos`,
    /// which shows none (`LevelEventHandler`'s `VAULT_ACTIVATE`).
    fn vault_activation_connections(&mut self, pos: [i32; 3]) -> bool {
        let Some(vault) = self.level.ticker(pos) else {
            return false;
        };
        let state = self.level.block_state(pos[0], pos[1], pos[2]).unwrap_or(0);
        if !melon_world::ticker::is_vault(state) {
            return false;
        }
        let own = (&self.player, self.uuid);
        let player = |id| super::block_entity_sounds::seen_player(&self.entities, own, id);
        let mut out = Vec::new();
        let rng = self.particles.engine.rng();
        let at = (pos, state);
        super::block_entity_sounds::vault_connection_particles(
            at,
            &vault.vault,
            player,
            rng,
            &mut out,
        );
        self.particles.engine.request_all(out);
        true
    }

    /// The explosion packet's blast and debris (`handleExplosion`).
    pub(super) fn explosion_particles(&mut self, explosion: &Explosion) {
        let center = DVec3::from_array(explosion.center);
        let engine = &mut self.particles.engine;
        if let Some(particle) = explosion.particle {
            engine.request(Spawn::new(particle, center, DVec3::X));
        }
        engine.explosions.track(
            center,
            explosion.radius,
            explosion.block_count,
            explosion.debris.clone(),
        );
    }

    /// The crumbs of a block this client broke (`spawnDestroyParticles`).
    pub(super) fn own_break_particles(&mut self, pos: [i32; 3], state: u16) {
        let tick = self.ticks;
        self.particles
            .own_breaks
            .retain(|(_, at)| tick.saturating_sub(*at) <= OWN_BREAK_TICKS);
        self.particles.own_breaks.push((pos, tick));
        self.with_particles(|engine, world| client::terrain::destroy(engine, world, pos, state));
    }

    /// A crumb off the face being mined (`addBreakingBlockEffects`).
    pub(super) fn mining_particles(
        &mut self,
        pos: [i32; 3],
        face: melon_world::block::direction::Direction,
    ) {
        self.with_particles(|engine, world| client::terrain::crack(engine, world, pos, face));
    }

    /// `spawnItemParticles` of eating or drinking `item`, `count` crumbs.
    pub(super) fn eating_particles(&mut self, item: u16, count: u32) {
        let eye = self.player.tick_eye();
        let yaw = self.player.y_rot();
        let pitch = self.player.pitch();
        let mut out = Vec::new();
        own::item_crumbs(
            item,
            eye,
            yaw,
            pitch,
            count,
            self.particles.engine.rng(),
            &mut out,
        );
        self.particles.engine.request_all(out);
    }

    /// One tick of the particles.
    pub(super) fn tick_particles(&mut self, ui: &WorldContext) {
        let config = ui.config;
        let eye = self.player.tick_eye();
        self.particles.engine.status = config.particles;
        self.particles.engine.camera = eye;
        let center = eye.floor().as_ivec3();
        self.tick_own_particles();
        let biomes = &self.level_info.biomes;
        let level = &self.level;
        let ambient = |pos: IVec3| -> &[(Kind, f32)] {
            level
                .biome(pos.x, pos.y, pos.z)
                .and_then(|id| biomes.biome(id))
                .map_or(&[], |b| b.ambient_particles.as_slice())
        };
        let rains_at = |pos: IVec3| {
            level
                .biome(pos.x, pos.y, pos.z)
                .and_then(|id| biomes.biome(id))
                .is_some_and(|b| b.precipitation() == melon_world::weather::Precipitation::Rain)
        };
        let rain = self.weather.rain;
        let raining_at = |pos: IVec3| {
            rain > 0.2 && level.motion_blocking_height(pos.x, pos.z) <= pos.y && rains_at(pos)
        };
        let own = self.joined.session.info.entity_id;
        let (entities, player) = (&self.entities, &self.player);
        let lookup = |id: i32| entity_box(entities, player, own, id);
        let nearest = |at: DVec3, d: f64| nearest_player(entities, player, own, at, d);
        let held = self.inventory.selected_stack().item;
        let creative = self.game_mode.current == melon_world::game_mode::GameMode::Creative;
        let marker = [
            pumpkin_data::item::Item::BARRIER.id,
            pumpkin_data::item::Item::LIGHT.id,
        ]
        .contains(&held.id)
        .then_some(held.registry_key)
        .filter(|_| creative);
        let night_ambience = melon_world::atmosphere::has_day(&self.level_info.dimension_type)
            && self.clocks.environment(0.0).night_ambience();
        let world = World {
            nearest_player: &nearest,
            raining_at: &raining_at,
            sky_light: self.effects.sky_light_level(),
            marker,
            scoping_eye: self.scoping_eye(),
            thundering: self.weather.thunder > 0.9,
            game_time: self.clocks.game_time(),
            creaking_active: night_ambience,
            firefly_bush_sounds: night_ambience,
            ..World::plain(level, &lookup)
        };
        let engine = &mut self.particles.engine;
        let mut out = Vec::new();
        // `ClientLevel.tickWeatherEffects`, after `tickTime` moved the clock
        // on: a random of its own for the splashes and the rain's sound.
        let mut weather_random = JavaRandom::new(client::weather::rain_seed(
            self.clocks.game_time().wrapping_add(1),
        ));
        let rain_spot = client::weather::rain_splashes(
            &world,
            (center, i32::from(config.weather_radius)),
            self.weather.rain,
            config.particles,
            &rains_at,
            &mut weather_random,
            &mut out,
        );
        client::blocks::campfires(&world, engine.rng(), center, &mut out);
        for e in entities.iter() {
            if e.id == own || e.tick_pos().distance_squared(eye) > 32.0 * 32.0 {
                continue;
            }
            let Some(body) = entity_box(entities, player, own, e.id) else {
                continue;
            };
            let ticking = client::mobs::Ticking {
                body,
                crouching: e.appearance.crouching(),
                sprinting: e.appearance.sprinting(),
            };
            client::mobs::tick(&world, &ticking, engine.rng(), &mut out);
        }
        engine.request_all(out);
        let sounds =
            client::animate_tick(engine, &mut self.randoms.level, &world, center, &ambient);
        engine.tick(&world);
        let fireworks = engine.take_firework_sounds();
        let popped = engine.take_sounds();
        self.play_local_sounds(sounds);
        self.play_particle_sounds(popped);
        self.rain_sound(rain_spot, &mut weather_random);
        for sound in fireworks {
            // `playLocalSound(.., AMBIENT, 20, pitch, true)`.
            let seed = self.randoms.level.next_long();
            let instance = melon_audio::SoundInstance::of(sound.event)
                .on(melon_audio::source::SoundSource::Ambient)
                .volume(20.0)
                .pitch(sound.pitch)
                .at(sound.at.to_array())
                .seeded(seed);
            self.play_local(instance, true);
        }
    }

    /// The player's own.
    fn tick_own_particles(&mut self) {
        let feet = self.player.feet();
        let vel = self.player.velocity();
        let in_water = self.player.in_water();
        let mut out = Vec::new();
        let rng = self.particles.engine.rng();
        let spectator = self.game_mode.current.is_spectator();
        if self.player.sprinting() && !in_water && !spectator && !self.keys.flags.on(KeyFlag::Sneak)
        {
            let on = [
                feet.x.floor().saturating_as::<i32>(),
                (feet.y - 0.2).floor().saturating_as::<i32>(),
                feet.z.floor().saturating_as::<i32>(),
            ];
            let state = self.level.block_state(on[0], on[1], on[2]).unwrap_or(0);
            own::sprint_dust(feet, 0.6, vel, (on, state), rng, &mut out);
        }
        if in_water && !self.particles.was_in_water && !spectator && self.ticks > 1 {
            own::water_splash(feet, 0.6, vel, rng, &mut out);
        }
        self.particles.was_in_water = in_water;
        self.particles.engine.request_all(out);
    }

    /// This frame's particle draws.
    pub(super) fn particle_draws(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        camera: &Camera,
        frustum: &melon_world::culling::frustum::Frustum,
        partial: f32,
        out: &mut Vec<ParticleDraw>,
    ) {
        self.particles
            .engine
            .set_looks(&assets.models, &assets.particle_sprites);
        // `-left`, `up` and the yaw (`Camera.yRot`) of vanilla's camera.
        let right = -camera.left();
        let up = camera.up();
        let yaw = melon_core::math::angle::axis_angle(
            Vec3::Y,
            (180.0 - camera.look().y_rot) * melon_core::math::DEG_TO_RAD,
        );
        let view = View {
            origin: camera.position.floor().as_ivec3(),
            camera: camera.position,
            right,
            up,
            yaw,
            partial,
            frustum: Some(frustum),
        };
        self.particles.meshes.draws(
            renderer,
            (&assets.root, assets.atlas),
            self.particles.engine.quads(),
            &self.level,
            &view,
            out,
        );
    }

    /// Everything gone: a new level, a respawn, a dimension.
    pub(super) fn clear_particles(&mut self, renderer: &mut ActiveRenderer) {
        self.particles.engine.clear();
        self.particles.meshes.clear(renderer);
        self.particles.own_breaks.clear();
    }
}

/// Whether a stack spawns crumbs when used (`Consumable.hasConsumeParticles`).
pub(super) fn has_consume_particles(stack: &pumpkin_data::item_stack::ItemStack) -> bool {
    use pumpkin_data::data_component_impl::ConsumableImpl;
    stack
        .get_data_component::<ConsumableImpl>()
        .is_some_and(|c| c.consume_particles)
}
