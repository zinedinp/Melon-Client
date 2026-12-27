//! What the client keeps of a spawner's or trial spawner's block entity:
//! the mob shown inside and how it spins (`BaseSpawner`,
//! `TrialSpawnerStateData`).

use miraculix::cast::Cast;
use pumpkin_data::entity::EntityType;
use pumpkin_data::{Block, BlockStateId};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_nbt::tag::NbtTag;

/// `BaseSpawner`'s default `spawnDelay`.
const DEFAULT_DELAY: i32 = 20;
/// `BaseSpawner`'s default `minSpawnDelay`.
const DEFAULT_MIN_DELAY: i32 = 200;
/// `BaseSpawner`'s default `requiredPlayerRange`.
const DEFAULT_PLAYER_RANGE: i32 = 16;
/// `SpawnerRenderState.scale` before the mob's size shrinks it.
const DISPLAY_SCALE: f32 = 0.53125;

/// Which of the two spawners a block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnerBlock {
    /// `SpawnerBlock`.
    Mob,
    /// `TrialSpawnerBlock`.
    Trial,
}

impl SpawnerBlock {
    /// The spawner `state` is, if it is one.
    #[must_use]
    pub fn of(state: u16) -> Option<Self> {
        let block = BlockStateId::new(state)?.to_block_id();
        if block == Block::SPAWNER.id {
            Some(Self::Mob)
        } else if block == Block::TRIAL_SPAWNER.id {
            Some(Self::Trial)
        } else {
            None
        }
    }
}

/// What a mob spawner's tag says of its mob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagMob {
    /// No `SpawnData`: the spawner keeps the mob it has.
    Unsaid,
    /// A `SpawnData` that names no entity the client knows.
    Unknown,
    /// The entity type id it names.
    Type(u16),
}

/// What a block entity's tag says to a spawner, read for both kinds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpawnerTag {
    /// The mob spawner's `SpawnData`.
    mob: TagMob,
    /// The trial spawner's `spawn_data`, likewise.
    trial_mob: Option<u16>,
    delay: i32,
    min_delay: i32,
    player_range: i32,
    /// The trial spawner's `next_mob_spawns_at`.
    next_spawn_at: i64,
}

/// `Spawner.getSpawnEntityDisplayName`'s entity: the one the `SpawnData`
/// under `key` of a spawner's tag names in its `entity`, if it is known.
#[must_use]
pub fn spawn_data_mob(tag: &NbtCompound, key: &str) -> Option<&'static EntityType> {
    let id = tag
        .get_compound(key)?
        .get_compound("entity")?
        .get_string("id")?;
    EntityType::from_name(id)
}

impl SpawnerTag {
    /// `BaseSpawner.load` and `TrialSpawnerStateData.Packed`'s fields of a
    /// block entity's tag; `None` when it is no compound.
    #[must_use]
    pub fn from_nbt(tag: &NbtTag) -> Option<Self> {
        let NbtTag::Compound(tag) = tag else {
            return None;
        };
        // `CompoundTag.getIntOr`: any number, else the default.
        let int = |name: &str, default: i32| {
            tag.get(name)
                .and_then(NbtTag::as_numeric_int)
                .unwrap_or(default)
        };
        Some(Self {
            mob: match (
                tag.get_compound("SpawnData"),
                spawn_data_mob(tag, "SpawnData"),
            ) {
                (None, _) => TagMob::Unsaid,
                (Some(_), None) => TagMob::Unknown,
                (Some(_), Some(ty)) => TagMob::Type(ty.id),
            },
            trial_mob: spawn_data_mob(tag, "spawn_data").map(|ty| ty.id),
            delay: tag
                .get("Delay")
                .and_then(NbtTag::as_numeric_short)
                .map_or(DEFAULT_DELAY, i32::from),
            min_delay: int("MinSpawnDelay", DEFAULT_MIN_DELAY),
            player_range: int("RequiredPlayerRange", DEFAULT_PLAYER_RANGE),
            next_spawn_at: tag.get_long("next_mob_spawns_at").unwrap_or(0),
        })
    }
}

/// A spawner's client state.
#[derive(Clone, Debug, PartialEq)]
pub struct Spawner {
    /// The entity type id of the mob inside.
    mob: Option<u16>,
    /// `BaseSpawner.spawnDelay`, counted down while a player is near.
    delay: i32,
    min_delay: i32,
    player_range: i32,
    /// `TrialSpawnerStateData.nextMobSpawnsAt`, a game time.
    next_spawn_at: i64,
    /// The mob's turn in tenths of a rotation step, this tick and the last.
    spin: f64,
    old_spin: f64,
}

impl Default for Spawner {
    fn default() -> Self {
        Self {
            mob: None,
            delay: DEFAULT_DELAY,
            min_delay: DEFAULT_MIN_DELAY,
            player_range: DEFAULT_PLAYER_RANGE,
            next_spawn_at: 0,
            spin: 0.0,
            old_spin: 0.0,
        }
    }
}

impl Spawner {
    /// A spawner of `block` as `tag` describes it.
    #[must_use]
    pub fn loaded(block: SpawnerBlock, tag: &SpawnerTag) -> Self {
        let mut spawner = Self::default();
        spawner.load(block, tag);
        spawner
    }

    /// Takes over a block entity tag. A mob spawner keeps its mob when the
    /// tag has no `SpawnData`; a trial spawner's is whatever the tag says.
    /// The spin goes on.
    pub fn load(&mut self, block: SpawnerBlock, tag: &SpawnerTag) {
        match block {
            SpawnerBlock::Mob => {
                self.delay = tag.delay;
                self.min_delay = tag.min_delay;
                self.player_range = tag.player_range;
                match tag.mob {
                    TagMob::Unsaid => {}
                    TagMob::Unknown => self.mob = None,
                    TagMob::Type(id) => self.mob = Some(id),
                }
            }
            SpawnerBlock::Trial => {
                self.mob = tag.trial_mob;
                self.next_spawn_at = tag.next_spawn_at;
            }
        }
    }

    /// The mob shown inside.
    #[must_use]
    pub fn mob(&self) -> Option<&'static EntityType> {
        EntityType::from_raw(self.mob?)
    }

    /// `requiredPlayerRange`: how near a player has to be for a mob spawner
    /// to run, negative for anywhere.
    #[must_use]
    pub fn player_range(&self) -> f64 {
        f64::from(self.player_range)
    }

    /// `BaseSpawner.clientTick` with a player in range (`near`) or not:
    /// the delay runs down and the mob turns faster the closer the spawn
    /// is. Whether it burns this tick (smoke and a flame).
    pub fn tick(&mut self, near: bool) -> bool {
        self.old_spin = self.spin;
        if !near || self.mob.is_none() {
            return false;
        }
        if self.delay > 0 {
            self.delay -= 1;
        }
        let step = 1000.0 / (self.delay.nearest_as::<f32>() + 200.0);
        self.spin = (self.spin + f64::from(step)) % 360.0;
        true
    }

    /// `TrialSpawner.tickClient`'s turn at `speed`
    /// (`TrialSpawnerState.spinningMobSpeed`), faster the closer the next
    /// spawn is to `game_time`.
    pub fn tick_trial(&mut self, speed: f64, game_time: i64) {
        let delay = self.next_spawn_at.saturating_sub(game_time).max(0);
        self.old_spin = self.spin;
        self.spin = (self.spin + speed / (delay.nearest_as::<f64>() + 200.0)) % 360.0;
    }

    /// `BaseSpawner.onEventTriggered`'s event 1: mobs spawned, the delay
    /// starts over.
    pub fn spawned(&mut self) {
        self.delay = self.min_delay;
    }

    /// `SpawnerRenderState.spin`: the mob's turn at `partial`, in degrees.
    #[must_use]
    pub fn spin(&self, partial: f32) -> f32 {
        let turn = self.old_spin + (self.spin - self.old_spin) * f64::from(partial);
        turn.nearest_as::<f32>() * 10.0
    }
}

/// `TrialSpawnerState.spinningMobSpeed` of a trial spawner's block state:
/// `None` in the states that show no mob.
#[must_use]
pub fn trial_spin_speed(state: u16) -> Option<f64> {
    match crate::particle::client::prop(state, "trial_spawner_state").as_deref() {
        Some("waiting_for_players") => Some(200.0),
        Some("active") => Some(1000.0),
        _ => None,
    }
}

/// `SpawnerRenderState.scale` for a mob of `size` (width, height): it
/// fits the cage, shrunk by its longer side once that is over a block.
#[must_use]
pub fn display_scale((width, height): (f32, f32)) -> f32 {
    let longest = width.max(height);
    if longest > 1.0 {
        DISPLAY_SCALE / longest
    } else {
        DISPLAY_SCALE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compound(entries: Vec<(&str, NbtTag)>) -> NbtCompound {
        let mut c = NbtCompound::new();
        for (k, v) in entries {
            c.put(k, v);
        }
        c
    }

    fn spawn_data(id: &str) -> NbtTag {
        let entity = compound(vec![("id", NbtTag::String(id.into()))]);
        NbtTag::Compound(compound(vec![("entity", NbtTag::Compound(entity))]))
    }

    fn tag(entries: Vec<(&str, NbtTag)>) -> SpawnerTag {
        SpawnerTag::from_nbt(&NbtTag::Compound(compound(entries))).unwrap()
    }

    #[test]
    fn a_mob_spawner_shows_the_mob_its_spawn_data_names() {
        let read = tag(vec![
            ("SpawnData", spawn_data("minecraft:zombie")),
            ("Delay", NbtTag::Short(55)),
            ("MinSpawnDelay", NbtTag::Short(100)),
            ("RequiredPlayerRange", NbtTag::Short(8)),
        ]);
        let spawner = Spawner::loaded(SpawnerBlock::Mob, &read);
        assert_eq!(spawner.mob().map(|ty| ty.id), Some(EntityType::ZOMBIE.id));
        assert_eq!((spawner.delay, spawner.min_delay), (55, 100));
        assert!((spawner.player_range() - 8.0).abs() < f64::EPSILON);
        // A trial spawner reads its own key, not the mob spawner's.
        assert!(Spawner::loaded(SpawnerBlock::Trial, &read).mob().is_none());
    }

    #[test]
    fn a_tag_without_spawn_data_keeps_the_mob_and_an_unknown_one_clears_it() {
        let mut spawner = Spawner::loaded(
            SpawnerBlock::Mob,
            &tag(vec![("SpawnData", spawn_data("minecraft:spider"))]),
        );
        spawner.load(SpawnerBlock::Mob, &tag(vec![("Delay", NbtTag::Short(3))]));
        assert_eq!(spawner.mob().map(|ty| ty.id), Some(EntityType::SPIDER.id));
        assert_eq!((spawner.delay, spawner.min_delay), (3, DEFAULT_MIN_DELAY));
        let unknown = tag(vec![("SpawnData", spawn_data("minecraft:no_such_mob"))]);
        spawner.load(SpawnerBlock::Mob, &unknown);
        assert!(spawner.mob().is_none());
        assert!(SpawnerTag::from_nbt(&NbtTag::Int(1)).is_none());
    }

    #[test]
    fn a_trial_spawner_shows_what_the_tag_says_or_nothing() {
        let read = tag(vec![
            ("spawn_data", spawn_data("breeze")),
            ("next_mob_spawns_at", NbtTag::Long(1200)),
        ]);
        let mut spawner = Spawner::loaded(SpawnerBlock::Trial, &read);
        assert_eq!(spawner.mob().map(|ty| ty.id), Some(EntityType::BREEZE.id));
        assert_eq!(spawner.next_spawn_at, 1200);
        spawner.load(SpawnerBlock::Trial, &tag(vec![]));
        assert!(spawner.mob().is_none());
    }

    #[test]
    fn the_mob_turns_faster_as_the_spawn_comes_closer() {
        let read = tag(vec![
            ("SpawnData", spawn_data("zombie")),
            ("Delay", NbtTag::Short(2)),
        ]);
        let mut spawner = Spawner::loaded(SpawnerBlock::Mob, &read);
        assert!(spawner.tick(true));
        // The delay runs down first: 1000 / (1 + 200).
        let first = f64::from(1000.0_f32 / 201.0);
        assert_eq!((spawner.delay, spawner.spin), (1, first));
        assert!(spawner.tick(true));
        assert!(spawner.tick(true));
        assert_eq!(spawner.delay, 0);
        assert_eq!(spawner.spin - spawner.old_spin, 5.0);
        // Half way between the last two ticks, ten degrees a step.
        let half = (spawner.old_spin + 2.5).nearest_as::<f32>() * 10.0;
        assert!((spawner.spin(0.5) - half).abs() < 1e-3);
        // With nobody near it stands still.
        assert!(!spawner.tick(false));
        assert_eq!(spawner.spin(0.5), spawner.spin(1.0));
        spawner.spawned();
        assert_eq!(spawner.delay, DEFAULT_MIN_DELAY);
    }

    #[test]
    fn a_spawner_without_a_mob_neither_turns_nor_burns() {
        let mut spawner = Spawner::default();
        assert!(!spawner.tick(true));
        assert_eq!((spawner.delay, spawner.spin), (DEFAULT_DELAY, 0.0));
    }

    #[test]
    fn a_trial_spawner_turns_at_its_states_speed() {
        let mut spawner = Spawner::loaded(
            SpawnerBlock::Trial,
            &tag(vec![("next_mob_spawns_at", NbtTag::Long(300))]),
        );
        spawner.tick_trial(1000.0, 100);
        assert_eq!(spawner.spin, 2.5);
        // Past the spawn time the delay is zero.
        spawner.tick_trial(200.0, 5000);
        assert_eq!((spawner.old_spin, spawner.spin), (2.5, 3.5));
        let state = |name: &str| {
            Block::TRIAL_SPAWNER
                .states
                .iter()
                .map(|s| s.id.as_u16())
                .find(|&s| {
                    crate::particle::client::prop(s, "trial_spawner_state").as_deref() == Some(name)
                })
                .unwrap()
        };
        assert_eq!(trial_spin_speed(state("active")), Some(1000.0));
        assert_eq!(trial_spin_speed(state("waiting_for_players")), Some(200.0));
        assert_eq!(trial_spin_speed(state("cooldown")), None);
    }

    #[test]
    fn a_mob_larger_than_a_block_is_shrunk_to_fit_the_cage() {
        assert_eq!(display_scale((0.6, 0.9)), DISPLAY_SCALE);
        assert_eq!(display_scale((0.6, 1.95)), DISPLAY_SCALE / 1.95);
        assert_eq!(display_scale((4.0, 2.0)), DISPLAY_SCALE / 4.0);
    }

    #[test]
    fn only_the_two_spawner_blocks_are_spawners() {
        let of = |block: &Block| SpawnerBlock::of(block.default_state.id.as_u16());
        assert_eq!(of(&Block::SPAWNER), Some(SpawnerBlock::Mob));
        assert_eq!(of(&Block::TRIAL_SPAWNER), Some(SpawnerBlock::Trial));
        assert_eq!(of(&Block::VAULT), None);
    }
}
