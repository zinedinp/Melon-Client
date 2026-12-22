//! What block entities' client tickers play: `TrialSpawner.tickClient`'s ambience.

use super::InWorld;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_core::util::random::JavaRandom;
use melon_world::particle::client::prop;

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

impl InWorld {
    /// `Level.tickBlockEntities`' client tickers that sound: `playLocalSound` at the
    /// block's middle, seeded from the level's random.
    pub(super) fn tick_block_entity_sounds(&mut self) {
        for pos in self.level.tickers() {
            let state = self.level.block_state(pos[0], pos[1], pos[2]).unwrap_or(0);
            let random = &mut self.randoms.level;
            if let Some(sound) = trial_spawner(state, random) {
                let at = super::sounds::block_center(pos);
                let sound = sound.at(at).seeded(random.next_long());
                self.audio.push(sound);
            }
        }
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
