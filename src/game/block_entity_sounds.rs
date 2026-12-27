//! What block entities' client tickers play and show: `TrialSpawner.tickClient`'s
//! ambience, `VaultBlockEntity.Client.tick`'s and `PotentSulfurBlockEntity`'s.

use super::InWorld;
use glam::DVec3;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_core::util::random::JavaRandom;
use melon_world::level::Level;
use melon_world::particle::client::{block_name, prop};
use melon_world::particle::{Kind, ParticleData, ParticleSpec, Spawn};
use melon_world::ticker::{Ticker, VaultShared, geyser_launch, noxious_gas_source};
use miraculix::cast::Cast;

/// `PotentSulfurBlockEntity.PARTICLE_FREQUENCY_TICKS`.
const PARTICLE_TICKS: i64 = 20;
/// `PotentSulfurBlockEntity.SOUND_FREQUENCY_TICKS`.
const SOUND_TICKS: i64 = 40;

/// `TrialSpawner.tickClient`: while it `isCapableOfSpawning` (waiting for players, or
/// active), a 2% chance a tick of its ambience, rolled from the level's random.
fn trial_spawner(state: u16, random: &mut JavaRandom) -> Option<SoundInstance<'static>> {
    let capable = matches!(
        prop(state, "trial_spawner_state").as_deref(),
        Some("waiting_for_players" | "active")
    );
    if !capable || random.next_float() > 0.02 {
        return None;
    }
    let event = if prop(state, "ominous").as_deref() == Some("true") {
        "block.trial_spawner.ambient_ominous"
    } else {
        "block.trial_spawner.ambient"
    };
    let volume = random.next_float() * 0.25 + 0.75;
    let pitch = random.next_float() + 0.5;
    Some(
        SoundInstance::of(event)
            .on(SoundSource::Blocks)
            .volume(volume)
            .pitch(pitch),
    )
}

/// `Mth.nextDouble`.
fn next_double(random: &mut JavaRandom, min: f64, max: f64) -> f64 {
    if min >= max {
        min
    } else {
        random.next_double() * (max - min) + min
    }
}

/// `VaultBlockEntity.Client.PARTICLE_TICK_RATE`.
const VAULT_PARTICLE_TICKS: i64 = 20;

/// A player as `Level.getPlayerByUUID` finds it: `position()` and `getBbHeight()`.
#[derive(Clone, Copy)]
pub(super) struct Seen {
    feet: DVec3,
    height: f32,
}

/// `VaultBlockEntity.Client.keyholePos`: half a block out of its face, 1.75 up.
fn keyhole(pos: [i32; 3], state: u16) -> DVec3 {
    let (dx, dz) = match prop(state, "facing").as_deref() {
        Some("north") => (0.0, -1.0),
        Some("south") => (0.0, 1.0),
        Some("west") => (-1.0, 0.0),
        Some("east") => (1.0, 0.0),
        _ => (0.0, 0.0),
    };
    let [x, y, z] = pos.map(f64::from);
    DVec3::new(x + 0.5 + dx * 0.5, y + 1.75, z + 0.5 + dz * 0.5)
}

/// `VaultBlockEntity.Client.emitConnectionParticlesForNearbyPlayers`: two to
/// five from the keyhole toward the middle of each connected player in
/// `connected_particles_range` (`isWithinConnectionRange`, block positions).
pub(super) fn vault_connection_particles(
    (pos, state): ([i32; 3], u16),
    shared: &VaultShared,
    player: impl Fn(uuid::Uuid) -> Option<Seen>,
    random: &mut JavaRandom,
    out: &mut Vec<Spawn>,
) {
    if shared.connected_players.is_empty() {
        return;
    }
    let from = keyhole(pos, state);
    let range = shared.connected_particles_range * shared.connected_particles_range;
    for &id in &shared.connected_players {
        let Some(seen) = player(id) else {
            continue;
        };
        // `blockPosition().distSqr(pos)`.
        let block = seen.feet.floor().to_array().map(Cast::saturating_as::<i32>);
        let dist = (0..3)
            .map(|i| f64::from(block[i]) - f64::from(pos[i]))
            .map(|d| d * d)
            .sum::<f64>();
        if dist > range {
            continue;
        }
        // `emitConnectionParticlesForPlayer`.
        let middle = seen.feet + DVec3::new(0.0, f64::from(seen.height / 2.0), 0.0);
        let to = middle - from;
        let count = random.next_int(4) + 2;
        for _ in 0..count {
            let mut jitter = || f64::from(random.next_float() - 0.5);
            let vel = to + DVec3::new(jitter(), jitter(), jitter());
            out.push(Spawn::simple(Kind::VaultConnection, from, vel));
        }
    }
}

/// `VaultBlockEntity.Client.emitIdleParticles`: half the ticks a smoke
/// somewhere in the cage (`randomPosInsideCage`), and a flame with it while
/// it shows an item.
fn vault_idle_particles(vault: &Ticker, state: u16, random: &mut JavaRandom, out: &mut Vec<Spawn>) {
    if random.next_float() > 0.5 {
        return;
    }
    let [x, y, z] = vault.pos.map(f64::from);
    let at = DVec3::new(
        x + next_double(random, 0.1, 0.9),
        y + next_double(random, 0.25, 0.75),
        z + next_double(random, 0.1, 0.9),
    );
    out.push(Spawn::simple(Kind::Smoke, at, DVec3::ZERO));
    if vault.vault.display_item {
        let flame = if prop(state, "ominous").as_deref() == Some("true") {
            Kind::SoulFireFlame
        } else {
            Kind::SmallFlame
        };
        out.push(Spawn::simple(flame, at, DVec3::ZERO));
    }
}

/// `VaultBlockEntity.Client.playIdleSounds`: while it shows an item, a 2%
/// chance a tick of its ambience.
fn vault_idle_sound(vault: &Ticker, random: &mut JavaRandom) -> Option<SoundInstance<'static>> {
    if !vault.vault.display_item || random.next_float() > 0.02 {
        return None;
    }
    let volume = random.next_float() * 0.25 + 0.75;
    let pitch = random.next_float() + 0.5;
    Some(
        SoundInstance::of("block.vault.ambient")
            .on(SoundSource::Blocks)
            .volume(volume)
            .pitch(pitch),
    )
}

/// What a potent sulfur's client ticker does this tick (`PotentSulfurBlock.getTicker`).
enum Sulfur {
    /// `CLIENT_NOXIOUS_GAS_TICKER`'s cloud at its source.
    Gas(DVec3),
    /// `CLIENT_GEYSER_PLUME_TICKER`: the plume, its sound, or both.
    Geyser {
        plume: Option<Spawn>,
        sound: Option<(&'static str, [f64; 3])>,
    },
}

/// `PotentSulfurBlock.getTicker`'s client tickers at game time `now`.
fn potent_sulfur(level: &Level, sulfur: &Ticker, state: u16, now: i64) -> Option<Sulfur> {
    let block_at = |[x, y, z]: [i32; 3]| level.block_state(x, y, z).unwrap_or(0);
    let sound = match prop(state, "potent_sulfur_state").as_deref()? {
        "wet" | "dormant" => {
            if now % PARTICLE_TICKS != 0 {
                return None;
            }
            let source = noxious_gas_source(block_at, sulfur.pos)?;
            return Some(Sulfur::Gas(DVec3::from_array(
                source.map(|c| f64::from(c) + 0.5),
            )));
        }
        "erupting" => "block.potent_sulfur.geyser_eruption_active",
        "continuous" => "block.potent_sulfur.geyser_continuous_eruption_active",
        _ => return None,
    };
    let source = noxious_gas_source(block_at, sulfur.pos)?;
    let since = now.wrapping_sub(sulfur.since);
    // `spawnGeyserParticle`: the water between, at the source's bottom middle.
    let plume = (since % PARTICLE_TICKS == 0).then(|| {
        let spec = ParticleSpec {
            kind: Kind::Geyser,
            data: ParticleData::Geyser {
                water_blocks: source[1] - sulfur.pos[1] - 1,
            },
        };
        let [x, y, z] = source.map(f64::from);
        Spawn::new(spec, DVec3::new(x + 0.5, y, z + 0.5), DVec3::ZERO)
    });
    let sound = (since % SOUND_TICKS == 0).then(|| (sound, super::sounds::block_center(source)));
    Some(Sulfur::Geyser { plume, sound })
}

/// `Level.getPlayerByUUID`: the local player or a tracked one.
pub(super) fn seen_player(
    entities: &melon_world::entity::tracker::Entities,
    own: (&melon_world::player::PlayerState, uuid::Uuid),
    id: uuid::Uuid,
) -> Option<Seen> {
    let (player, own_id) = own;
    if id == own_id {
        return Some(Seen {
            feet: player.feet(),
            height: player.box_height().nearest_as::<f32>(),
        });
    }
    let entity = entities
        .iter()
        .find(|e| e.kind == melon_world::entity::kind::EntityKind::Player && e.uuid == id)?;
    Some(Seen {
        feet: entity.tick_pos(),
        height: entity.size().1,
    })
}

impl InWorld {
    /// The client tickers of the blocks the block entity meshes don't
    /// draw: their sounds and particles, then the spawners' spin.
    pub(super) fn tick_block_entity_tickers(&mut self) {
        self.tick_block_entity_sounds();
        self.tick_spawners();
    }

    /// `Level.tickBlockEntities`' client tickers: `playLocalSound`, seeded
    /// from the level's random, `addParticle`, and the geyser's push of the
    /// local player (`LAUNCH_ENTITY_TICKER`, after the plume).
    fn tick_block_entity_sounds(&mut self) {
        let now = self.clocks.game_time();
        let mut particles = Vec::new();
        let own = (&self.player, self.uuid);
        let mut launches = Vec::new();
        for ticker in self.level.tickers() {
            let pos = ticker.pos;
            let state = self.level.block_state(pos[0], pos[1], pos[2]).unwrap_or(0);
            let random = &mut self.randoms.level;
            let sound = match block_name(state) {
                "trial_spawner" => trial_spawner(state, random).map(|s| (s, pos)),
                "vault" => {
                    // `VaultBlockEntity.Client.tick`: connections, idle particles, sound.
                    if now % VAULT_PARTICLE_TICKS == 0 {
                        let player = |id| seen_player(&self.entities, own, id);
                        let shared = &ticker.vault;
                        vault_connection_particles(
                            (pos, state),
                            shared,
                            player,
                            random,
                            &mut particles,
                        );
                    }
                    vault_idle_particles(ticker, state, random, &mut particles);
                    vault_idle_sound(ticker, random).map(|s| (s, pos))
                }
                "potent_sulfur" => match potent_sulfur(&self.level, ticker, state, now) {
                    Some(Sulfur::Gas(at)) => {
                        particles.push(Spawn::simple(Kind::NoxiousGasCloud, at, DVec3::ZERO));
                        None
                    }
                    Some(Sulfur::Geyser { plume, sound }) => {
                        particles.extend(plume);
                        if let Some((event, at)) = sound {
                            let sound = SoundInstance::of(event).on(SoundSource::Blocks);
                            self.audio.push(sound.at(at).seeded(random.next_long()));
                        }
                        let block_at =
                            |[x, y, z]: [i32; 3]| self.level.block_state(x, y, z).unwrap_or(0);
                        launches.extend(geyser_launch(block_at, pos));
                        None
                    }
                    None => None,
                },
                _ => None,
            };
            if let Some((sound, pos)) = sound {
                let at = super::sounds::block_center(pos);
                let sound = sound.at(at).seeded(random.next_long());
                self.audio.push(sound);
            }
        }
        // Velocity draws nothing from the random: after the loop is the same.
        for launch in &launches {
            self.player.geyser_launch(launch);
        }
        self.particles.engine.request_all(particles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn a_vault_links_its_keyhole_to_connected_players_in_range() {
        let state = Block::VAULT
            .states
            .iter()
            .map(|s| s.id.as_u16())
            .find(|&s| prop(s, "facing").as_deref() == Some("north"))
            .unwrap();
        let near = uuid::Uuid::from_u128(1);
        let far = uuid::Uuid::from_u128(2);
        let shared = VaultShared {
            connected_players: vec![far, near, uuid::Uuid::from_u128(3)],
            ..VaultShared::default()
        };
        let player = |id| {
            let x = if id == near {
                4.9
            } else if id == far {
                5.0
            } else {
                return None;
            };
            Some(Seen {
                feet: DVec3::new(x, 0.0, 0.0),
                height: 1.8,
            })
        };
        let mut out = Vec::new();
        let mut random = JavaRandom::new(5);
        vault_connection_particles(([0, 0, 0], state), &shared, player, &mut random, &mut out);
        // Block x 4 is 4.0 away, block x 5 past 4.5.
        assert!((2..=5).contains(&out.len()), "{}", out.len());
        let from = DVec3::new(0.5, 1.75, 0.0);
        let to = DVec3::new(4.9, 0.9, 0.0) - from;
        for spawn in &out {
            assert_eq!(spawn.pos, from);
            assert!((spawn.aux - to).abs().max_element() <= 0.5);
        }
    }

    #[test]
    fn only_a_spawner_that_can_spawn_hums() {
        let states = Block::TRIAL_SPAWNER.states;
        let hums = |state: u16| {
            let mut random = JavaRandom::new(3);
            (0..2000)
                .filter_map(|_| trial_spawner(state, &mut random))
                .count()
        };
        let named = |name: &str| {
            states
                .iter()
                .map(|s| s.id.as_u16())
                .find(|&s| prop(s, "trial_spawner_state").as_deref() == Some(name))
                .unwrap()
        };
        assert_eq!(hums(named("cooldown")), 0);
        let active = hums(named("active"));
        assert!((20..60).contains(&active), "{active}");
    }
}
