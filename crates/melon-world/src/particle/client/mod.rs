//! Particles the client makes up by itself, with no packet asking.

use glam::{DVec3, IVec3};
use pumpkin_data::{Block, BlockStateId};

use super::{Kind, ParticleEngine, Spawn, World};
use melon_core::util::random::JavaRandom;

pub mod ambient;
pub mod blocks;
pub mod entity;
pub mod faces;
pub mod fluids;
pub mod glimmer;
pub mod mobs;
pub mod sounds;
pub mod terrain;
pub mod weather;

/// `animateTick`: this many tries a tick, in each of two radii.
const ANIMATE_TRIES: u32 = 667;

/// A block's registry name, `air` for none.
#[must_use]
pub fn block_name(state: u16) -> &'static str {
    BlockStateId::new(state).map_or("air", |id| Block::from_state_id(id).name)
}

/// A block state's property `key`, as its value's name.
#[must_use]
pub fn prop(state: u16, key: &str) -> Option<String> {
    let id = BlockStateId::new(state)?;
    let block = Block::from_state_id(id);
    block.properties(id).and_then(|p| {
        p.to_props()
            .into_iter()
            .find(|prop| prop.key_str() == key)
            .map(|prop| prop.value_str().to_string())
    })
}

/// Whether the state is `lit=true`.
#[must_use]
pub fn lit(state: u16) -> bool {
    prop(state, "lit").as_deref() == Some("true")
}

/// The biome's ambient particles at a block, with each one's chance a tick.
pub(crate) type AmbientAt<'a> = &'a dyn Fn(IVec3) -> &'a [(Kind, f32)];

/// `ClientLevel.playLocalSound`'s `SoundSource`, of the sounds a block plays
/// by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundChannel {
    /// `SoundSource.BLOCKS`.
    Blocks,
    /// `SoundSource.AMBIENT`.
    Ambient,
}

/// A sound `animateTick` plays (`playLocalSound`, never distance-delayed).
#[derive(Clone, Debug, PartialEq)]
pub struct LocalSound {
    pub event: &'static str,
    pub channel: SoundChannel,
    /// Where it plays; `None` for `playPlayerSound`, on the player.
    pub at: Option<DVec3>,
    pub volume: f32,
    pub pitch: f32,
    /// `playLocalSound`'s seed: the level random's next long.
    pub seed: i64,
}

/// What `animateTick` makes: particles and sounds, with the level's
/// random (`Level.random`) for what vanilla rolls from it rather than the
/// block's own `animateRandom`.
#[derive(Debug)]
pub struct Animation<'r> {
    pub spawns: Vec<Spawn>,
    pub sounds: Vec<LocalSound>,
    level_random: &'r mut JavaRandom,
}

impl<'r> Animation<'r> {
    pub fn new(level_random: &'r mut JavaRandom) -> Self {
        Self {
            spawns: Vec::new(),
            sounds: Vec::new(),
            level_random,
        }
    }

    /// `Level.random`.
    pub fn level_random(&mut self) -> &mut JavaRandom {
        self.level_random
    }

    /// `addParticle`.
    pub fn push(&mut self, spawn: Spawn) {
        self.spawns.push(spawn);
    }

    /// `playLocalSound(x, y, z, ...)`.
    pub fn sound(
        &mut self,
        event: &'static str,
        channel: SoundChannel,
        at: DVec3,
        volume: f32,
        pitch: f32,
    ) {
        self.sounds.push(LocalSound {
            event,
            channel,
            at: Some(at),
            volume,
            pitch,
            seed: self.level_random.next_long(),
        });
    }

    /// `playPlayerSound`: on the player.
    pub fn player_sound(
        &mut self,
        event: &'static str,
        channel: SoundChannel,
        volume: f32,
        pitch: f32,
    ) {
        self.sounds.push(LocalSound {
            event,
            channel,
            at: None,
            volume,
            pitch,
            seed: self.level_random.next_long(),
        });
    }
}

/// `ClientLevel.animateTick`: random blocks within 16 and 32 of `center`.
/// The particles go to `engine`; the sounds come back.
pub fn animate_tick(
    engine: &mut ParticleEngine,
    level_random: &mut JavaRandom,
    world: &World,
    center: IVec3,
    ambient: AmbientAt,
) -> Vec<LocalSound> {
    let mut animate_random = JavaRandom::create();
    let mut out = Animation::new(level_random);
    for _ in 0..ANIMATE_TRIES {
        for radius in [16, 32] {
            let rng = out.level_random();
            let pos = center
                + IVec3::new(
                    rng.next_int(radius) - rng.next_int(radius),
                    rng.next_int(radius) - rng.next_int(radius),
                    rng.next_int(radius) - rng.next_int(radius),
                );
            animate_block(world, pos, ambient, &mut animate_random, &mut out);
        }
    }
    engine.request_all(out.spawns);
    out.sounds
}

/// `doAnimateTick` of one block: the block and its fluid roll from
/// `animateRandom`; the drip, the marker and the ambient particles from the
/// level's random.
fn animate_block(
    world: &World,
    pos: IVec3,
    ambient: AmbientAt,
    rng: &mut JavaRandom,
    out: &mut Animation<'_>,
) {
    let Some(state) = world.level.block_state(pos.x, pos.y, pos.z) else {
        return;
    };
    if state != 0 {
        blocks::animate(world, state, pos, rng, out);
        glimmer::animate(world, state, pos, rng, out);
        sounds::animate(world, state, pos, rng, out);
        fluids::animate(world, state, pos, rng, out);
    }
    if world
        .marker
        .is_some_and(|marker| block_name(state) == marker)
    {
        let spec = super::ParticleSpec::block(Kind::BlockMarker, state);
        out.push(Spawn::new(
            spec,
            pos.as_dvec3() + DVec3::splat(0.5),
            DVec3::ZERO,
        ));
    }
    let ambient = ambient(pos);
    if !ambient.is_empty() && !full_block(world, pos) {
        for &(kind, chance) in ambient {
            let rng = out.level_random();
            if rng.next_float() <= chance {
                let at = DVec3::new(
                    f64::from(pos.x) + rng.next_double(),
                    f64::from(pos.y) + rng.next_double(),
                    f64::from(pos.z) + rng.next_double(),
                );
                out.push(Spawn::simple(kind, at, DVec3::ZERO));
            }
        }
    }
}

/// `isCollisionShapeFullBlock`.
pub(crate) fn full_block(world: &World, pos: IVec3) -> bool {
    let mut boxes = crate::physics::block_shapes(world.level, (pos.x, pos.y, pos.z));
    let full = |b: crate::physics::Aabb| {
        let min = b.min - pos.as_dvec3();
        let max = b.max - pos.as_dvec3();
        min.max_element() <= 1.0e-7 && max.min_element() >= 1.0 - 1.0e-7
    };
    match (boxes.next(), boxes.next()) {
        (Some(only), None) => full(only),
        _ => false,
    }
}
