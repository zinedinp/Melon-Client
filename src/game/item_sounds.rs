//! The sounds of the local player's own item uses, which the server plays
//! to everyone else: buckets, glass bottles, the spyglass and goat horns.

use super::InWorld;
use super::sounds::block_center;
use super::tickable_sounds::PlayerBoundSound;
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_audio::tickable::{SoundRandom, TickableSound};
use melon_world::fluid::{FluidKind, FluidState, fluid_of};
use melon_world::game_mode::GameMode;
use melon_world::particle::client::prop;
use melon_world::pick::{self, BlockHit};
use pumpkin_data::BlockStateId;
use pumpkin_data::data_component_impl::InstrumentImpl;
use pumpkin_data::instrument::Instrument;
use pumpkin_data::item_stack::ItemStack;

/// `BucketPickup.getPickupSound` of the block a bucket picks up, `None` for
/// one it can't (`LiquidBlock` only from a source).
fn bucket_pickup_sound(state: u16) -> Option<&'static str> {
    let id = BlockStateId::new(state)?;
    match pumpkin_data::Block::from_state_id(id).name {
        "water" if fluid_of(state).is_some_and(FluidState::is_source) => Some("item.bucket.fill"),
        "lava" if fluid_of(state).is_some_and(FluidState::is_source) => {
            Some("item.bucket.fill_lava")
        }
        "powder_snow" => Some("item.bucket.fill_powder_snow"),
        // `SimpleWaterloggedBlock.getPickupSound`: water's.
        _ if prop(state, "waterlogged").as_deref() == Some("true") => Some("item.bucket.fill"),
        _ => None,
    }
}

/// `BucketItem.playEmptySound` (`MobBucketItem`'s on the neutral source) of
/// a bucket that pours a fluid, with whether that fluid is water.
fn bucket_empty_sound(key: &str) -> Option<(&'static str, SoundSource, bool)> {
    Some(match key {
        "water_bucket" => ("item.bucket.empty", SoundSource::Blocks, true),
        "lava_bucket" => ("item.bucket.empty_lava", SoundSource::Blocks, false),
        "pufferfish_bucket" | "salmon_bucket" | "cod_bucket" | "tropical_fish_bucket" => {
            ("item.bucket.empty_fish", SoundSource::Neutral, true)
        }
        "axolotl_bucket" => ("item.bucket.empty_axolotl", SoundSource::Neutral, true),
        "tadpole_bucket" => ("item.bucket.empty_tadpole", SoundSource::Neutral, true),
        _ => return None,
    })
}

/// A `SimpleWaterloggedBlock`, which takes a water bucket in.
fn waterloggable(state: u16) -> bool {
    prop(state, "waterlogged").is_some()
}

/// `emptyContents`' `canPlace`: air, `canBeReplaced(fluid)` or a block to
/// waterlog; with `sneaking` on the clicked side, only air.
fn can_pour(state: u16, water: bool, sneaking: bool) -> bool {
    let Some(id) = BlockStateId::new(state) else {
        return true;
    };
    let block_state = id.to_state();
    if block_state.is_air() {
        return true;
    }
    let name = pumpkin_data::Block::from_state_id(id).name;
    // `BlockBehaviour.canBeReplaced(state, fluid)`; the end portals refuse.
    let replaceable = (block_state.replaceable() || !block_state.is_solid())
        && !matches!(name, "end_portal" | "end_gateway");
    (replaceable || water && waterloggable(state)) && !sneaking
}

impl InWorld {
    /// `Item.getPlayerPOVHitResult`: the block in reach along the look,
    /// stopped by source fluids too with `sources`.
    fn pov_hit(&self, sources: bool) -> Option<BlockHit> {
        let eye = self.player.tick_eye();
        let reach = self.block_interaction_range();
        let end = eye + self.player.forward_vector().as_dvec3() * reach;
        if sources {
            pick::clip_blocks_and_sources(&self.level, eye, end)
        } else {
            pick::clip_blocks(&self.level, eye, end)
        }
    }

    fn block_state_at(&self, [x, y, z]: [i32; 3]) -> u16 {
        self.level.block_state(x, y, z).unwrap_or(0)
    }

    /// `Player.mayUseItemAt` as far as the client knows: `mayBuild`.
    fn may_build(&self) -> bool {
        matches!(
            self.game_mode.current,
            GameMode::Survival | GameMode::Creative
        )
    }

    /// `BucketItem.use` of the empty bucket and `BottleItem.use` filling
    /// from water: their sounds, and whether the use succeeds. A dragon's
    /// breath cloud isn't looked for.
    pub(super) fn fill_from_source(&mut self, key: &str) -> bool {
        let Some(hit) = self.pov_hit(true) else {
            return false;
        };
        let state = self.block_state_at(hit.pos);
        if key == "glass_bottle" {
            if !fluid_of(state).is_some_and(|f| f.kind == FluidKind::Water) {
                return false;
            }
            // `playGlassBottleFillSound`: `Level.playSound(player, ..)` at its feet.
            let feet = self.player.feet().to_array();
            let sound = SoundInstance::of("item.bottle.fill").on(SoundSource::Neutral);
            self.queue_use_sound(sound.at(feet));
            return true;
        }
        if !self.may_build() {
            return false;
        }
        let Some(sound) = bucket_pickup_sound(state) else {
            return false;
        };
        // `player.playSound(pickupSound)`: `LocalPlayer.playSound`.
        self.play_as_player(SoundInstance::of(sound));
        true
    }

    /// `BucketItem.use` of a full bucket: `emptyContents`' sound where it
    /// pours, the clicked block when it takes water in, else beside it; in
    /// a dimension where water evaporates, a fizz.
    pub(super) fn pour_bucket_sound(&mut self, key: &str) {
        let Some((empty, source, water)) = bucket_empty_sound(key) else {
            return;
        };
        let Some(hit) = self.pov_hit(false) else {
            return;
        };
        if !self.may_build() {
            return;
        }
        let beside = hit.neighbour();
        let clicked = self.block_state_at(hit.pos);
        let first = if water && waterloggable(clicked) {
            hit.pos
        } else {
            beside
        };
        let sneaking = self.keys.flags.on(super::keys::KeyFlag::Sneak);
        let Some(pos) = [(first, sneaking), (beside, false)]
            .into_iter()
            .find(|&(pos, sneaking)| can_pour(self.block_state_at(pos), water, sneaking))
            .map(|(pos, _)| pos)
        else {
            return;
        };
        let at = block_center(pos);
        if water && self.level_info.dimension_type.water_evaporates() {
            let random = &mut self.randoms.level;
            let pitch = 2.6 + (random.next_float() - random.next_float()) * 0.8;
            let fizz = SoundInstance::of("block.fire.extinguish")
                .on(SoundSource::Blocks)
                .volume(0.5)
                .pitch(pitch);
            self.queue_use_sound(fizz.at(at));
            return;
        }
        self.queue_use_sound(SoundInstance::of(empty).on(source).at(at));
    }

    /// `InstrumentItem.play`: `Level.playSound(player, player, ..)`, bound
    /// to the player, on the records' source at a sixteenth of its range.
    pub(super) fn play_instrument(&mut self, stack: &ItemStack) {
        let Some(instrument) = stack
            .get_data_component::<InstrumentImpl>()
            .and_then(|i| Instrument::from_name(&i.instrument))
        else {
            return;
        };
        let mut sound = TickableSound::new(instrument.sound().to_name(), SoundSource::Records);
        sound.volume = instrument.range() / 16.0;
        sound.position = self.player.feet().to_array();
        sound.random = SoundRandom::Seeded(self.randoms.thread_safe.next_long());
        let bound = PlayerBoundSound::new(sound, self.audio.life);
        self.audio.ticking.play(Box::new(bound));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn a_bucket_picks_up_sources_waterlogged_blocks_and_powder_snow() {
        let water = Block::WATER.default_state.id.as_u16();
        assert_eq!(bucket_pickup_sound(water), Some("item.bucket.fill"));
        let flowing = Block::WATER.states[3].id.as_u16();
        assert_eq!(bucket_pickup_sound(flowing), None);
        let lava = Block::LAVA.default_state.id.as_u16();
        assert_eq!(bucket_pickup_sound(lava), Some("item.bucket.fill_lava"));
        let snow = Block::POWDER_SNOW.default_state.id.as_u16();
        assert_eq!(
            bucket_pickup_sound(snow),
            Some("item.bucket.fill_powder_snow")
        );
        let logged = Block::OAK_SLAB
            .states
            .iter()
            .map(|s| s.id.as_u16())
            .find(|&s| prop(s, "waterlogged").as_deref() == Some("true"))
            .unwrap();
        assert_eq!(bucket_pickup_sound(logged), Some("item.bucket.fill"));
        assert_eq!(
            bucket_pickup_sound(Block::STONE.default_state.id.as_u16()),
            None
        );
    }

    #[test]
    fn a_bucket_pours_into_air_plants_and_waterloggable_blocks() {
        let stone = Block::STONE.default_state.id.as_u16();
        let grass = Block::SHORT_GRASS.default_state.id.as_u16();
        let slab = Block::OAK_SLAB.default_state.id.as_u16();
        assert!(can_pour(0, false, true));
        assert!(!can_pour(stone, true, false));
        assert!(can_pour(grass, false, false));
        assert!(!can_pour(grass, false, true));
        assert!(can_pour(slab, true, false));
        assert!(!can_pour(slab, false, false));
    }
}
