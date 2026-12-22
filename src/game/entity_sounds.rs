//! What entities play themselves on the client: the `Level.playLocalSound` calls of their
//! ticks and synced data updates, rolled from each entity's own random.

use super::InWorld;
use super::sounds::sound_type;
use glam::DVec3;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_audio::tickable::{SoundRandom, TickableSound, TickableSoundInstance};
use melon_core::bits::Bits;
use melon_core::math::angle::{self, DEG_TO_RAD};
use melon_core::util::random::JavaRandom;
use melon_world::entity::appearance::AppearanceFlag;
use melon_world::entity::kind::EntityKind;
use melon_world::entity::tracker::ClientEntity;
use melon_world::level::Level;
use miraculix::cast::Cast;
use pumpkin_data::{Block, BlockDirection, BlockStateId};
use rustc_hash::FxHashMap;
use std::f32::consts::{PI, TAU};

/// `Enderman.playStareSound`: at most once in this many ticks.
const STARE_COOLDOWN: i32 = 400;
/// `EnderDragonPhase.SITTING_FLAMING` to `SITTING_ATTACKING`: the
/// `AbstractDragonSittingPhase`s, whose `isSitting` holds.
const DRAGON_SITTING: std::ops::RangeInclusive<i32> = 5..=7;
/// `EnderDragonPhase.SITTING_ATTACKING`.
const DRAGON_SITTING_ATTACKING: i32 = 7;
/// `Mob.getAmbientSoundInterval`, which `Breeze` keeps.
const AMBIENT_INTERVAL: i32 = 80;
/// `CopperGolemState.IDLE`.
const GOLEM_IDLE: i32 = 0;
/// `Sniffer.State.SEARCHING` and `DIGGING`.
const SNIFFER_SEARCHING: i32 = 4;
const SNIFFER_DIGGING: i32 = 5;

/// What the entities that play sounds themselves keep between ticks, by id.
#[derive(Default)]
pub(super) struct EntityClocks {
    by_id: FxHashMap<i32, Clocks>,
    /// The ids to visit this tick, kept for its buffer.
    ids: Vec<i32>,
}

/// One entity's fields its sounds go by.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Clocks {
    uuid: uuid::Uuid,
    /// `Enderman.lastStareSound`, and the stares heard so far.
    last_stare: i32,
    stares: u8,
    /// `Guardian.clientSideTouchedGround`.
    touched_ground: bool,
    /// `EnderDragon.flapTime`, `oFlapTime` and `growlTime`.
    flap: f32,
    prev_flap: f32,
    growl: i32,
    /// `Breeze.soundTick` and `Mob.ambientSoundTime`.
    whirl: i32,
    ambient: i32,
    /// `CopperGolem.idleAnimationStartTick`.
    idle_start: i32,
    /// `Sniffer`'s state as last seen, and the tick its `diggingAnimationState` started.
    sniffer_state: i32,
    dig_start: i32,
}

impl Clocks {
    fn new(uuid: uuid::Uuid) -> Self {
        Self {
            uuid,
            last_stare: i32::MIN,
            stares: 0,
            touched_ground: false,
            flap: 0.0,
            prev_flap: 0.0,
            growl: 100,
            whirl: 0,
            ambient: 0,
            idle_start: 0,
            sniffer_state: 0,
            dig_start: 0,
        }
    }
}

melon_core::bits! {
    /// [`View`]'s on/off fields.
    enum Is {
        Silent,
        /// `isAlive`: health above 0.
        Alive,
        /// It ticked: no frozen level holds it still.
        Ticking,
        OnGround,
        InWater,
        NoAi,
        /// A guardian's `loadedAndEntityCanStandOn(blockPosition().below())`.
        StandingBelow,
    }
}

/// What a tick reads of an entity and of the blocks around it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    id: i32,
    kind: EntityKind,
    pos: DVec3,
    eye_y: f64,
    /// The [`Is`]es that hold.
    is: Bits<Is>,
    velocity: DVec3,
    tick_count: i32,
    stares: u8,
    dragon_phase: i32,
    copper_state: i32,
    copper_weather: i32,
    sniffer_state: i32,
    /// The block under a sniffer's head (`getHeadBlock().below()`).
    dig_block: u16,
}

impl View {
    fn of(entity: &ClientEntity, level: &Level, ticking: bool) -> Self {
        let a = &entity.appearance;
        let pos = entity.tick_pos();
        let stands_below = matches!(
            entity.kind,
            EntityKind::Guardian | EntityKind::ElderGuardian
        ) && {
            let [x, y, z] = pos.floor().to_array().map(Cast::saturating_as::<i32>);
            level.block_state(x, y - 1, z).is_some_and(|state| {
                BlockStateId::new(state)
                    .is_some_and(|id| id.to_state().is_side_solid(BlockDirection::Up))
            })
        };
        let dig_block = if entity.kind == EntityKind::Sniffer {
            let head = sniffer_head_block(pos, entity.yaw_degrees(1.0), entity.pitch_degrees(1.0));
            level
                .block_state(head[0], head[1] - 1, head[2])
                .unwrap_or(0)
        } else {
            0
        };
        let is = Bits::of(&[])
            .with(Is::Silent, a.flags.on(AppearanceFlag::Silent))
            .with(Is::Alive, a.health > 0.0)
            .with(Is::Ticking, ticking)
            .with(Is::OnGround, entity.on_ground)
            .with(Is::InWater, entity.in_water)
            .with(Is::NoAi, a.no_ai())
            .with(Is::StandingBelow, stands_below);
        Self {
            id: entity.id,
            kind: entity.kind,
            pos,
            eye_y: pos.y + f64::from(entity.eye_height()),
            is,
            velocity: entity.velocity(),
            tick_count: entity.tick_count(),
            stares: a.stares,
            dragon_phase: a.dragon_phase,
            copper_state: a.copper_state,
            copper_weather: a.copper_weather,
            sniffer_state: a.sniffer_state,
            dig_block,
        }
    }
}

/// A sound an entity played: `playLocalSound(x, y, z, ..)` at `at`, else
/// `playLocalSound(entity, ..)`, bound to it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Played {
    id: i32,
    event: &'static str,
    source: SoundSource,
    volume: f32,
    pitch: f32,
    at: Option<DVec3>,
}

impl Played {
    fn at(view: &View, at: DVec3, event: &'static str, volume: f32, pitch: f32) -> Self {
        Self {
            id: view.id,
            event,
            source: source_of(view.kind),
            volume,
            pitch,
            at: Some(at),
        }
    }

    fn bound(view: &View, event: &'static str, volume: f32, pitch: f32) -> Self {
        Self {
            at: None,
            ..Self::at(view, view.pos, event, volume, pitch)
        }
    }
}

/// `getSoundSource`: the monsters' `HOSTILE`, else `NEUTRAL`.
fn source_of(kind: EntityKind) -> SoundSource {
    match kind {
        EntityKind::Sniffer | EntityKind::CopperGolem => SoundSource::Neutral,
        _ => SoundSource::Hostile,
    }
}

/// Whether entities of `kind` play sounds of their own here.
fn plays_own(kind: EntityKind) -> bool {
    matches!(
        kind,
        EntityKind::Blaze
            | EntityKind::Enderman
            | EntityKind::Guardian
            | EntityKind::ElderGuardian
            | EntityKind::Phantom
            | EntityKind::EnderDragon
            | EntityKind::Breeze
            | EntityKind::CopperGolem
            | EntityKind::Sniffer
    )
}

/// One entity's sounds this tick.
fn tick_one(view: &View, clock: &mut Clocks, random: &mut JavaRandom, out: &mut Vec<Played>) {
    // Synced data plays as it comes, frozen or not.
    match view.kind {
        EntityKind::Enderman => enderman(view, clock, out),
        EntityKind::Sniffer if view.sniffer_state != clock.sniffer_state => {
            // `Sniffer.onSyncedDataUpdated`: the packet came before this tick.
            clock.sniffer_state = view.sniffer_state;
            if view.sniffer_state == SNIFFER_DIGGING {
                clock.dig_start = view.tick_count - 1;
            }
        }
        _ => {}
    }
    if !view.is.on(Is::Ticking) {
        return;
    }
    match view.kind {
        EntityKind::Blaze => blaze(view, random, out),
        EntityKind::Guardian | EntityKind::ElderGuardian => guardian(view, clock, out),
        EntityKind::Phantom => phantom(view, random, out),
        EntityKind::EnderDragon => ender_dragon(view, clock, random, out),
        EntityKind::Breeze => breeze(view, clock, random, out),
        EntityKind::CopperGolem => copper_golem(view, clock, random, out),
        EntityKind::Sniffer => sniffer(view, clock, out),
        _ => {}
    }
}

/// `Blaze.aiStep`'s burning.
fn blaze(view: &View, random: &mut JavaRandom, out: &mut Vec<Played>) {
    if random.next_int(24) == 0 && !view.is.on(Is::Silent) {
        let volume = 1.0 + random.next_float();
        let pitch = random.next_float() * 0.7 + 0.3;
        let at = view.pos + DVec3::splat(0.5);
        out.push(Played::at(view, at, "entity.blaze.burn", volume, pitch));
    }
}

/// `Enderman.onSyncedDataUpdated`'s `playStareSound`, at the eyes.
fn enderman(view: &View, clock: &mut Clocks, out: &mut Vec<Played>) {
    if view.stares == clock.stares {
        return;
    }
    clock.stares = view.stares;
    // `tickCount` as the packet came, the tick before this one.
    let tick = view.tick_count - 1;
    if tick >= clock.last_stare.saturating_add(STARE_COOLDOWN) {
        clock.last_stare = tick;
        if !view.is.on(Is::Silent) {
            let at = DVec3::new(view.pos.x, view.eye_y, view.pos.z);
            out.push(Played::at(view, at, "entity.enderman.stare", 2.5, 1.0));
        }
    }
}

/// `Guardian.aiStep`'s flop on land: rising again after it touched the ground.
fn guardian(view: &View, clock: &mut Clocks, out: &mut Vec<Played>) {
    if !view.is.on(Is::Alive) || view.is.on(Is::InWater) {
        return;
    }
    if view.velocity.y > 0.0 && clock.touched_ground && !view.is.on(Is::Silent) {
        let event = if view.kind == EntityKind::ElderGuardian {
            "entity.elder_guardian.flop"
        } else {
            "entity.guardian.flop"
        };
        out.push(Played::at(view, view.pos, event, 1.0, 1.0));
    }
    clock.touched_ground = view.velocity.y < 0.0 && view.is.on(Is::StandingBelow);
}

/// `Phantom.tick`'s wing cosine (`getUniqueFlapTickOffset` is `id * 3`).
fn wing_cos(id: i32, tick: i32) -> f32 {
    let ticks = id.wrapping_mul(3).wrapping_add(tick).nearest_as::<f32>();
    angle::cos(ticks * 7.448_451 * DEG_TO_RAD + PI)
}

/// `Phantom.tick`: a flap as the wings' cosine falls through zero.
fn phantom(view: &View, random: &mut JavaRandom, out: &mut Vec<Played>) {
    let tick = view.tick_count;
    if wing_cos(view.id, tick) > 0.0 && wing_cos(view.id, tick.wrapping_add(1)) <= 0.0 {
        let volume = 0.95 + random.next_float() * 0.05;
        let pitch = 0.95 + random.next_float() * 0.05;
        out.push(Played::bound(view, "entity.phantom.flap", volume, pitch));
    }
}

/// `EnderDragon.aiStep` on the client: `processFlappingMovement`'s `onFlap`, the growl,
/// `flapTime`, and `DragonSittingAttackingPhase.doClientTick`.
fn ender_dragon(view: &View, clock: &mut Clocks, random: &mut JavaRandom, out: &mut Vec<Played>) {
    const GROWL: &str = "entity.ender_dragon.growl";
    let cos = |flap: f32| angle::cos(flap * TAU);
    // `isFlapping`.
    if cos(clock.prev_flap) <= -0.3 && cos(clock.flap) >= -0.3 && !view.is.on(Is::Silent) {
        let pitch = 0.8 + random.next_float() * 0.3;
        out.push(Played::at(
            view,
            view.pos,
            "entity.ender_dragon.flap",
            5.0,
            pitch,
        ));
    }
    let sitting = DRAGON_SITTING.contains(&view.dragon_phase);
    if !view.is.on(Is::Silent) && !sitting {
        clock.growl -= 1;
        if clock.growl < 0 {
            let pitch = 0.8 + random.next_float() * 0.3;
            out.push(Played::at(view, view.pos, GROWL, 2.5, pitch));
            clock.growl = 200 + random.next_int(200);
        }
    }
    clock.prev_flap = clock.flap;
    if !view.is.on(Is::Alive) {
        return;
    }
    // The client's `inWall` stays false.
    let v = view.velocity;
    let horizontal = (v.x * v.x + v.z * v.z).sqrt().nearest_as::<f32>();
    let speed = 0.2 / (horizontal * 10.0 + 1.0) * 2.0_f64.powf(view.velocity.y).nearest_as::<f32>();
    clock.flap += if sitting { 0.1 } else { speed };
    if view.is.on(Is::NoAi) {
        clock.flap = 0.5;
        return;
    }
    if view.dragon_phase == DRAGON_SITTING_ATTACKING {
        let pitch = 0.8 + random.next_float() * 0.3;
        out.push(Played::at(view, view.pos, GROWL, 2.5, pitch));
    }
}

/// `Breeze.tick`'s `playWhirlSound`, then `Mob.baseTick`'s ambient sound, which
/// `Breeze.playAmbientSound` plays itself: on the client it has no target.
fn breeze(view: &View, clock: &mut Clocks, random: &mut JavaRandom, out: &mut Vec<Played>) {
    clock.whirl = if clock.whirl == 0 {
        random.next_int(80) + 1
    } else {
        clock.whirl - 1
    };
    if clock.whirl == 0 {
        let pitch = 0.7 + 0.4 * random.next_float();
        let volume = 0.8 + 0.2 * random.next_float();
        out.push(Played::bound(view, "entity.breeze.whirl", volume, pitch));
    }
    if view.is.on(Is::Alive) {
        let roll = random.next_int(1000);
        let time = clock.ambient;
        clock.ambient += 1;
        if roll < time {
            clock.ambient = -AMBIENT_INTERVAL;
            let event = if view.is.on(Is::OnGround) {
                "entity.breeze.idle_ground"
            } else {
                "entity.breeze.idle_air"
            };
            out.push(Played::bound(view, event, 1.0, 1.0));
        }
    }
}

/// `CopperGolem.setupAnimationStates`' idle head spin, ten ticks after its idle start.
fn copper_golem(view: &View, clock: &mut Clocks, random: &mut JavaRandom, out: &mut Vec<Played>) {
    if view.is.on(Is::NoAi) {
        return;
    }
    if view.copper_state != GOLEM_IDLE {
        clock.idle_start = 0;
        return;
    }
    let tick = view.tick_count;
    if clock.idle_start != tick && clock.idle_start == 0 {
        clock.idle_start = tick + 200 + random.next_int(40);
    }
    // Vanilla compares as floats, the same while ticks fit one.
    if tick == clock.idle_start + 10 {
        if !view.is.on(Is::Silent) {
            // `CopperGolemOxidationLevels`' `spinHeadSound`.
            let event = match view.copper_weather {
                2 => "entity.copper_golem_weathered.spin",
                3 => "entity.copper_golem_oxidized.spin",
                _ => "entity.copper_golem.spin",
            };
            out.push(Played::at(view, view.pos, event, 1.0, 1.0));
        }
        clock.idle_start = 0;
    }
}

/// `Sniffer.tick`: `playSearchingSound`, and `emitDiggingParticles`' hit sound of the
/// block it digs, between 1.7 and 6 seconds into the dig.
fn sniffer(view: &View, clock: &Clocks, out: &mut Vec<Played>) {
    let tick = view.tick_count;
    match view.sniffer_state {
        SNIFFER_SEARCHING if tick % 20 == 0 => {
            out.push(Played::bound(view, "entity.sniffer.searching", 1.0, 1.0));
        }
        SNIFFER_DIGGING => {
            // `getTimeInMillis` above 1700 and below 6000.
            let digging = (35..120).contains(&(tick - clock.dig_start));
            if digging && !invisible(view.dig_block) && tick % 10 == 0 {
                let hit = sound_type(view.dig_block).hit_sound;
                if !hit.is_empty() {
                    out.push(Played::bound(view, hit, 0.5, 0.5));
                }
            }
        }
        _ => {}
    }
}

/// `Sniffer.getHeadBlock`: 2.25 along `getForward` from the feet, 0.2 up.
fn sniffer_head_block(pos: DVec3, yaw: f32, pitch: f32) -> [i32; 3] {
    // `Vec3.directionFromRotation(xRot, yRot)`.
    let f = angle::cos(-yaw * DEG_TO_RAD - PI);
    let g = angle::sin(-yaw * DEG_TO_RAD - PI);
    let h = -angle::cos(-pitch * DEG_TO_RAD);
    let forward = DVec3::new(f64::from(g * h), 0.0, f64::from(f * h));
    let head = pos + forward * 2.25;
    [head.x, pos.y + 0.2, head.z].map(|c| c.floor().saturating_as::<i32>())
}

/// `getRenderShape() == INVISIBLE`.
fn invisible(state: u16) -> bool {
    let Some(id) = BlockStateId::new(state) else {
        return true;
    };
    let block = Block::from_state_id(id);
    [
        &Block::AIR,
        &Block::CAVE_AIR,
        &Block::VOID_AIR,
        &Block::WATER,
        &Block::LAVA,
        &Block::BARRIER,
        &Block::BUBBLE_COLUMN,
        &Block::END_GATEWAY,
        &Block::END_PORTAL,
        &Block::LIGHT,
        &Block::STRUCTURE_VOID,
        &Block::MOVING_PISTON,
    ]
    .iter()
    .any(|b| b.id == block.id)
}

impl InWorld {
    /// After the entities ticked: the sounds they played themselves.
    pub(super) fn tick_entity_sounds(&mut self) {
        let mut clocks = std::mem::take(&mut self.audio.entity_clocks);
        let entities = &self.entities;
        clocks
            .by_id
            .retain(|id, clock| entities.get(*id).is_some_and(|e| e.uuid == clock.uuid));
        clocks.ids.clear();
        let ids = entities.iter().filter(|e| plays_own(e.kind)).map(|e| e.id);
        clocks.ids.extend(ids);
        let mut played = Vec::new();
        for &id in &clocks.ids {
            let ticking = !self.entities.is_frozen(id);
            let Some(entity) = self.entities.get(id) else {
                continue;
            };
            let view = View::of(entity, &self.level, ticking);
            let clock = clocks
                .by_id
                .entry(id)
                .or_insert_with(|| Clocks::new(entity.uuid));
            if let Some(random) = self.entities.random_of(id) {
                tick_one(&view, clock, random, &mut played);
            }
        }
        self.audio.entity_clocks = clocks;
        for sound in played {
            self.play_own_entity_sound(sound);
        }
    }

    /// `ClientLevel.playLocalSound`, seeded from the level's random; a bound one is an
    /// `EntityBoundSoundInstance`, never started while the entity is silent.
    fn play_own_entity_sound(&mut self, played: Played) {
        let seed = self.randoms.level.next_long();
        if let Some(at) = played.at {
            let sound = SoundInstance::of(played.event)
                .on(played.source)
                .volume(played.volume)
                .pitch(played.pitch)
                .at(at.to_array())
                .seeded(seed);
            self.audio.push(sound);
            return;
        }
        let Some(entity) = self.entities.get(played.id) else {
            return;
        };
        if entity.appearance.flags.on(AppearanceFlag::Silent) {
            return;
        }
        let mut sound = TickableSound::new(played.event, played.source);
        sound.volume = played.volume;
        sound.pitch = played.pitch;
        sound.position = entity.tick_pos().to_array();
        sound.random = SoundRandom::Seeded(seed);
        let bound = EntityBoundSound {
            sound,
            id: played.id,
            uuid: entity.uuid,
        };
        self.audio.ticking.play(Box::new(bound));
    }
}

/// `EntityBoundSoundInstance`: follows its entity until it is gone.
struct EntityBoundSound {
    sound: TickableSound,
    id: i32,
    uuid: uuid::Uuid,
}

impl EntityBoundSound {
    fn entity<'w>(&self, world: &'w InWorld) -> Option<&'w ClientEntity> {
        world.entities.get(self.id).filter(|e| e.uuid == self.uuid)
    }
}

impl TickableSoundInstance for EntityBoundSound {
    type Context = InWorld;

    fn sound(&self) -> &TickableSound {
        &self.sound
    }

    fn tick(&mut self, world: &InWorld) {
        match self.entity(world) {
            Some(entity) => self.sound.position = entity.tick_pos().to_array(),
            None => self.sound.stop(),
        }
    }

    fn can_play_sound(&self, world: &InWorld) -> bool {
        self.entity(world)
            .is_some_and(|e| !e.appearance.flags.on(AppearanceFlag::Silent))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(kind: EntityKind) -> View {
        View {
            id: 7,
            kind,
            pos: DVec3::ZERO,
            eye_y: 1.0,
            is: Bits::of(&[Is::Alive, Is::Ticking]),
            velocity: DVec3::ZERO,
            tick_count: 1,
            stares: 0,
            dragon_phase: 10,
            copper_state: GOLEM_IDLE,
            copper_weather: 0,
            sniffer_state: 0,
            dig_block: 0,
        }
    }

    #[test]
    fn a_stare_sounds_once_in_twenty_seconds() {
        let mut clock = Clocks::new(uuid::Uuid::nil());
        let mut out = Vec::new();
        let mut v = view(EntityKind::Enderman);
        for (tick, stares) in [(1, 1), (300, 2), (402, 3)] {
            v.tick_count = tick;
            v.stares = stares;
            enderman(&v, &mut clock, &mut out);
        }
        assert_eq!(out.len(), 2);
        assert_eq!(clock.last_stare, 401);
        assert_eq!(out[0].at, Some(DVec3::new(0.0, 1.0, 0.0)));
    }

    #[test]
    fn a_guardian_flops_when_it_rises_after_landing() {
        let mut clock = Clocks::new(uuid::Uuid::nil());
        let mut out = Vec::new();
        let mut v = view(EntityKind::ElderGuardian);
        v.is.set(Is::StandingBelow, true);
        v.velocity.y = 0.4;
        guardian(&v, &mut clock, &mut out);
        assert_eq!(out, Vec::new());
        v.velocity.y = -0.1;
        guardian(&v, &mut clock, &mut out);
        assert!(clock.touched_ground);
        assert_eq!(out, Vec::new());
        v.velocity.y = 0.4;
        guardian(&v, &mut clock, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].event, "entity.elder_guardian.flop");
    }

    #[test]
    fn a_phantom_flaps_once_a_wingbeat() {
        let mut random = JavaRandom::new(1);
        let mut out = Vec::new();
        let mut v = view(EntityKind::Phantom);
        // 360 / 7.448451 degrees: a beat about every 48 ticks.
        for tick in 0..97 {
            v.tick_count = tick;
            phantom(&v, &mut random, &mut out);
        }
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|p| p.at.is_none()));
    }

    #[test]
    fn a_dragon_flaps_as_its_wings_come_back_up() {
        let mut clock = Clocks::new(uuid::Uuid::nil());
        let mut random = JavaRandom::new(1);
        let mut out = Vec::new();
        let v = view(EntityKind::EnderDragon);
        // Still in the air, `flapTime` grows 0.2 a tick: a beat every 5 ticks.
        for _ in 0..20 {
            ender_dragon(&v, &mut clock, &mut random, &mut out);
        }
        let flaps = out.iter().filter(|p| p.event == "entity.ender_dragon.flap");
        assert_eq!(flaps.count(), 4);
        assert_eq!(clock.growl, 80);
    }

    #[test]
    fn a_sniffer_hits_the_ground_only_mid_dig() {
        let mut clock = Clocks::new(uuid::Uuid::nil());
        let mut random = JavaRandom::new(1);
        let mut out = Vec::new();
        let mut v = view(EntityKind::Sniffer);
        v.sniffer_state = SNIFFER_DIGGING;
        v.dig_block = Block::DIRT.default_state.id.as_u16();
        for tick in 1..200 {
            v.tick_count = tick;
            tick_one(&v, &mut clock, &mut random, &mut out);
        }
        // Dug from tick 0: hits at 40, 50, ..., 110.
        assert_eq!(out.len(), 8);
        let gains: Vec<(f32, f32)> = out.iter().map(|p| (p.volume, p.pitch)).collect();
        assert_eq!(gains, vec![(0.5, 0.5); 8]);
    }
}
