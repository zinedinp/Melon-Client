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
use melon_world::ticker::{Ticker, noxious_gas_source};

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
    if vault.display_item {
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
    if !vault.display_item || random.next_float() > 0.02 {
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

impl InWorld {
    /// `Level.tickBlockEntities`' client tickers that sound or show:
    /// `playLocalSound`, seeded from the level's random, and `addParticle`.
    pub(super) fn tick_block_entity_sounds(&mut self) {
        let now = self.clocks.game_time();
        let mut particles = Vec::new();
        for ticker in self.level.tickers() {
            let pos = ticker.pos;
            let state = self.level.block_state(pos[0], pos[1], pos[2]).unwrap_or(0);
            let random = &mut self.randoms.level;
            let sound = match block_name(state) {
                "trial_spawner" => trial_spawner(state, random).map(|s| (s, pos)),
                "vault" => {
                    vault_idle_particles(&ticker, state, random, &mut particles);
                    vault_idle_sound(&ticker, random).map(|s| (s, pos))
                }
                "potent_sulfur" => match potent_sulfur(&self.level, &ticker, state, now) {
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
        self.particles.engine.request_all(particles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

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
