//! What blocks, entities and chests drop (`mod-client:loot/loot-tables`),
//! from `pumpkin_data::loot_table`: each table's possible drops with their
//! chance, amount and what they depend on.
//!
//! Known approximation: chances and amounts are for the plain case (no
//! enchantments, conditions on tools or mob state taken as met, notes say
//! which); amounts are per stack, not per table roll.

mod conditions;
mod eval;

use std::sync::{Arc, LazyLock};

use pumpkin_data::entity::EntityType;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::{Block, BlockId};
use rustc_hash::FxHashSet;

/// What a table belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Block,
    Entity,
    Chest,
}

/// What a drop depends on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    PlayerKill,
    SilkTouch,
    Shears,
    Looting,
    Fortune,
    SmeltsOnFire,
    /// Needs a certain tool.
    Tool,
    /// Only under conditions not listed here.
    Conditional,
    Enchanted,
    RandomDyes,
    SuspiciousStew,
}

/// One possible drop of a table.
#[derive(Clone)]
pub struct Drop {
    /// The item; its count is the amount when that is constant, else 1.
    pub stack: ItemStack,
    /// The chance it drops at all, 0 to 1.
    pub chance: f32,
    pub min: f32,
    pub max: f32,
    pub notes: Vec<Note>,
}

/// One loot table and what it can drop.
#[derive(Clone)]
pub struct LootTable {
    /// The loot table (`minecraft:blocks/stone`).
    pub id: String,
    pub kind: SourceKind,
    /// The block id, entity type or chest's structure key (`minecraft:simple_dungeon`).
    pub source: String,
    pub drops: Vec<Drop>,
}

static TABLES: LazyLock<Arc<[LootTable]>> = LazyLock::new(|| {
    let mut tables = blocks();
    tables.extend(entities());
    tables.extend(chests());
    tables.into()
});

/// Every block, entity and chest table that drops something, worked out on first use.
#[must_use]
pub fn tables() -> Arc<[LootTable]> {
    TABLES.clone()
}

/// Vanilla's `chests/*` loot tables; `pumpkin_data` keeps its key list private.
const CHESTS: &[&str] = &[
    "abandoned_camp_common_chest",
    "abandoned_camp_secret_chest",
    "abandoned_mineshaft",
    "ancient_city",
    "ancient_city_ice_box",
    "bastion_bridge",
    "bastion_hoglin_stable",
    "bastion_other",
    "bastion_treasure",
    "buried_treasure",
    "desert_pyramid",
    "end_city_treasure",
    "igloo_chest",
    "jungle_temple",
    "jungle_temple_dispenser",
    "nether_bridge",
    "pillager_outpost",
    "ruined_portal",
    "shipwreck_map",
    "shipwreck_supply",
    "shipwreck_treasure",
    "simple_dungeon",
    "spawn_bonus_chest",
    "stronghold_corridor",
    "stronghold_crossing",
    "stronghold_library",
    "trial_chambers/corridor",
    "trial_chambers/entrance",
    "trial_chambers/intersection",
    "trial_chambers/intersection_barrel",
    "trial_chambers/reward",
    "trial_chambers/reward_common",
    "trial_chambers/reward_ominous",
    "trial_chambers/reward_ominous_common",
    "trial_chambers/reward_ominous_rare",
    "trial_chambers/reward_ominous_unique",
    "trial_chambers/reward_rare",
    "trial_chambers/reward_unique",
    "trial_chambers/supply",
    "underwater_ruin_big",
    "underwater_ruin_small",
    "village/village_armorer",
    "village/village_butcher",
    "village/village_cartographer",
    "village/village_desert_house",
    "village/village_fisher",
    "village/village_fletcher",
    "village/village_mason",
    "village/village_plains_house",
    "village/village_savanna_house",
    "village/village_shepherd",
    "village/village_snowy_house",
    "village/village_taiga_house",
    "village/village_tannery",
    "village/village_temple",
    "village/village_toolsmith",
    "village/village_weaponsmith",
    "woodland_mansion",
];

/// The table at `key` (`blocks/stone`); none when it drops nothing.
fn table(key: &str, kind: SourceKind, source: String) -> Option<LootTable> {
    let drops = eval::drops(key);
    (!drops.is_empty()).then(|| LootTable {
        id: format!("minecraft:{key}"),
        kind,
        source,
        drops,
    })
}

/// `blocks/*`; a table several blocks share counts for the first.
fn blocks() -> Vec<LootTable> {
    let mut seen = FxHashSet::default();
    (0..BlockId::COUNT)
        .filter_map(BlockId::new)
        .map(Block::from_id)
        .filter_map(|block| {
            let key = block.loot_table?;
            let key = key.strip_prefix("minecraft:").unwrap_or(key);
            if !seen.insert(key) {
                return None;
            }
            table(key, SourceKind::Block, format!("minecraft:{}", block.name))
        })
        .collect()
}

/// `entities/*`.
fn entities() -> Vec<LootTable> {
    EntityType::ALL
        .iter()
        .filter_map(|entity| {
            table(
                &format!("entities/{}", entity.resource_name),
                SourceKind::Entity,
                format!("minecraft:{}", entity.resource_name),
            )
        })
        .collect()
}

/// `chests/*`.
fn chests() -> Vec<LootTable> {
    CHESTS
        .iter()
        .filter_map(|name| {
            table(
                &format!("chests/{name}"),
                SourceKind::Chest,
                format!("minecraft:{name}"),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pumpkin_data::item::Item;
    use pumpkin_data::loot_table::get_loot_table;

    use super::*;

    fn of(kind: SourceKind, source: &str) -> LootTable {
        tables()
            .iter()
            .find(|t| t.kind == kind && t.source == source)
            .cloned()
            .expect("table")
    }

    fn drop<'a>(table: &'a LootTable, item: &Item) -> &'a Drop {
        table
            .drops
            .iter()
            .find(|d| d.stack.item.id == item.id)
            .expect("drop")
    }

    #[test]
    fn zombie_drops_rotten_flesh_and_rare_iron() {
        let zombie = of(SourceKind::Entity, "minecraft:zombie");
        assert_eq!(zombie.id, "minecraft:entities/zombie");
        let flesh = drop(&zombie, &Item::ROTTEN_FLESH);
        assert_eq!((flesh.min, flesh.max), (0.0, 2.0));
        assert!(flesh.notes.contains(&Note::Looting));
        let iron = drop(&zombie, &Item::IRON_INGOT);
        assert!(iron.chance > 0.005 && iron.chance < 0.01, "{}", iron.chance);
        assert!(iron.notes.contains(&Note::PlayerKill));
    }

    #[test]
    fn ores_and_gravel() {
        let coal = of(SourceKind::Block, "minecraft:coal_ore");
        assert!(drop(&coal, &Item::COAL).notes.contains(&Note::Fortune));
        assert!(
            drop(&coal, &Item::COAL_ORE)
                .notes
                .contains(&Note::SilkTouch)
        );
        let gravel = of(SourceKind::Block, "minecraft:gravel");
        let flint = drop(&gravel, &Item::FLINT);
        assert!((flint.chance - 0.1).abs() < 1e-4);
        let planks = of(SourceKind::Block, "minecraft:oak_planks");
        let planks = drop(&planks, &Item::OAK_PLANKS);
        assert!((planks.chance - 1.0).abs() < f32::EPSILON && planks.notes.is_empty());
    }

    #[test]
    fn every_chest_table_exists() {
        for name in CHESTS {
            assert!(
                get_loot_table(&format!("chests/{name}")).is_some(),
                "{name}"
            );
        }
        let dungeon = of(SourceKind::Chest, "minecraft:simple_dungeon");
        assert_eq!(dungeon.id, "minecraft:chests/simple_dungeon");
        assert!(drop(&dungeon, &Item::NAME_TAG).chance < 1.0);
    }
}
