//! Where ores generate (`mod-client:world-generation/ore-generation`): the
//! expected blocks per chunk at each y, worked out from each ore feature's
//! placement.
//!
//! `pumpkin_data` only names the placed features and says which biomes use
//! them; their placement modifiers and ore settings are generated into
//! `pumpkin-world`, which this crate doesn't depend on, so `features::ORES`
//! holds vanilla's values for the `ore_*` placed features. A server's
//! datapacks stay unseen.

mod features;

use std::sync::{Arc, LazyLock};

use miraculix::cast::Cast;
use pumpkin_data::chunk::Biome;
use pumpkin_data::dimension::Dimension;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, get_tag_values};

use features::{Blocks, ORES, World};

/// One ore block in one dimension.
#[derive(Clone)]
pub struct Ore {
    /// The block (`minecraft:diamond_ore`).
    pub block: String,
    /// Its item, to show.
    pub item: ItemStack,
    /// The dimension (`minecraft:overworld`).
    pub dimension: String,
    /// The y of `per_y`'s first value.
    pub min_y: i32,
    /// Expected blocks per chunk at each y.
    pub per_y: Vec<f32>,
    /// Only in these biomes; empty for all.
    pub only_in: Vec<String>,
    /// More in these biomes.
    pub more_in: Vec<String>,
}

static ORES_ONCE: LazyLock<Arc<[Ore]>> = LazyLock::new(|| compute().into());

/// Every ore of vanilla's world generation, worked out on first use.
#[must_use]
pub fn ores() -> Arc<[Ore]> {
    ORES_ONCE.clone()
}

/// The dimensions ores are worked out for; [`Entry::dimension`] indexes it.
const DIMENSIONS: [&Dimension; 3] = [
    &Dimension::OVERWORLD,
    &Dimension::THE_NETHER,
    &Dimension::THE_END,
];

/// The share of deepslate at `y`: the overworld's `deepslate` surface rule
/// fades from all deepslate at y 0 to none at y 8.
fn deepslate_share(y: i32) -> f64 {
    (f64::from(8 - y) / 8.0).clamp(0.0, 1.0)
}

/// Index into [`DIMENSIONS`], by the biome's `is_nether`/`is_end` tags.
fn dimension_of(biome: &Biome) -> Option<usize> {
    let has = |tag| {
        get_tag_values(RegistryKey::WorldgenBiome, tag)
            .is_some_and(|names| names.contains(&biome.registry_id))
    };
    if biome.registry_id == "the_void" {
        None
    } else if has("minecraft:is_nether") {
        Some(1)
    } else if has("minecraft:is_end") {
        Some(2)
    } else {
        Some(0)
    }
}

/// One output: a block in a dimension, its levels and the biomes that limit it.
struct Entry {
    dimension: usize,
    block: &'static str,
    values: Vec<f64>,
    /// Some feature placing it is in most of the dimension's biomes.
    everywhere: bool,
    /// The biomes of the features that are not.
    biomes: Vec<&'static str>,
}

/// One ore per block and dimension.
fn compute() -> Vec<Ore> {
    let worlds = DIMENSIONS.map(World::of);
    let biomes: Vec<(usize, &Biome)> = Biome::ALL
        .iter()
        .filter_map(|b| Some((dimension_of(b)?, *b)))
        .collect();
    let mut entries: Vec<Entry> = Vec::new();
    for ore in ORES {
        for (dimension, world) in worlds.iter().enumerate() {
            let in_dimension = biomes.iter().filter(|(d, _)| *d == dimension);
            let total = in_dimension.clone().count();
            let users: Vec<&'static str> = in_dimension
                .filter(|(_, b)| {
                    b.features
                        .iter()
                        .flat_map(|step| step.iter())
                        .any(|f| *f == ore.feature)
                })
                .map(|(_, b)| b.registry_id)
                .collect();
            if users.is_empty() {
                continue;
            }
            // Most biomes counts as everywhere (`ore_copper` skips only dripstone caves).
            let everywhere = users.len() * 2 > total;
            let levels = ore.per_level(*world);
            let parts: Vec<(&'static str, Vec<f64>)> = match ore.blocks {
                Blocks::One(block) => vec![(block, levels)],
                Blocks::Layered(stone, deepslate) => {
                    let split = |deep: bool| {
                        (world.min_y..)
                            .zip(&levels)
                            .map(|(y, v)| {
                                let share = deepslate_share(y);
                                v * if deep { share } else { 1.0 - share }
                            })
                            .collect()
                    };
                    vec![(stone, split(false)), (deepslate, split(true))]
                }
            };
            for (block, values) in parts {
                let index = entries
                    .iter()
                    .position(|e| e.dimension == dimension && e.block == block)
                    .unwrap_or_else(|| {
                        entries.push(Entry {
                            dimension,
                            block,
                            values: vec![0.0; values.len()],
                            everywhere: false,
                            biomes: Vec::new(),
                        });
                        entries.len() - 1
                    });
                let entry = &mut entries[index];
                for (sum, v) in entry.values.iter_mut().zip(values) {
                    *sum += v;
                }
                if everywhere {
                    entry.everywhere = true;
                } else {
                    entry.biomes.extend(&users);
                }
            }
        }
    }
    entries.iter().filter_map(ore).collect()
}

/// The entry trimmed to the levels it reaches; none when it reaches none.
fn ore(entry: &Entry) -> Option<Ore> {
    let dimension = DIMENSIONS[entry.dimension];
    let item = Item::from_registry_key(entry.block)?;
    let first = entry.values.iter().position(|v| *v > 1e-6)?;
    let last = entry.values.iter().rposition(|v| *v > 1e-6)?;
    let mut biomes: Vec<String> = entry
        .biomes
        .iter()
        .map(|b| format!("minecraft:{b}"))
        .collect();
    biomes.sort_unstable();
    biomes.dedup();
    let (only_in, more_in) = if entry.everywhere {
        (Vec::new(), biomes)
    } else {
        (biomes, Vec::new())
    };
    Some(Ore {
        block: format!("minecraft:{}", entry.block),
        item: ItemStack::new(1, item),
        dimension: dimension.minecraft_name.to_owned(),
        min_y: dimension.min_y + first.saturating_as::<i32>(),
        per_y: entry.values[first..=last]
            .iter()
            .map(|v| v.nearest_as::<f32>())
            .collect(),
        only_in,
        more_in,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ore_of(block: &str) -> Ore {
        ores()
            .iter()
            .find(|o| o.block == block)
            .cloned()
            .expect("ore")
    }

    fn at(ore: &Ore, y: i32) -> f32 {
        (y - ore.min_y)
            .checked_as::<usize>()
            .and_then(|i| ore.per_y.get(i).copied())
            .unwrap_or(0.0)
    }

    #[test]
    fn diamonds_peak_at_the_bottom_and_stop_above_16() {
        // The trapezoid runs from -144 (80 below the bottom) to 16.
        let deep = ore_of("minecraft:deepslate_diamond_ore");
        assert_eq!(deep.min_y, -64);
        assert_eq!(deep.dimension, "minecraft:overworld");
        let peak = deep.per_y.iter().copied().fold(0.0, f32::max);
        assert!((at(&deep, -64) - peak).abs() < 0.2 * peak);
        assert!(at(&deep, -64) > at(&deep, -20));
        let stone = ore_of("minecraft:diamond_ore");
        // The trapezoid ends at 16; a vein reaches one more level up.
        assert!(stone.min_y + stone.per_y.len().saturating_as::<i32>() - 1 <= 17);
        assert!(at(&stone, 20).abs() < f32::EPSILON);
        assert!(stone.only_in.is_empty() && stone.more_in.is_empty());
    }

    #[test]
    fn every_ore_is_placed_and_has_an_item() {
        let biomes: Vec<_> = Biome::ALL
            .iter()
            .flat_map(|b| b.features.iter().flat_map(|step| step.iter()))
            .collect();
        for ore in ORES {
            assert!(
                biomes.contains(&&ore.feature),
                "{:?} is in no biome",
                ore.feature
            );
            let (Blocks::One(a) | Blocks::Layered(a, _)) = ore.blocks;
            let (Blocks::One(b) | Blocks::Layered(_, b)) = ore.blocks;
            assert!(Item::from_registry_key(a).is_some() && Item::from_registry_key(b).is_some());
        }
        let nether_gold = ore_of("minecraft:nether_gold_ore");
        assert_eq!(nether_gold.dimension, "minecraft:the_nether");
        assert_eq!(nether_gold.item.item.id, Item::NETHER_GOLD_ORE.id);
    }

    #[test]
    fn badlands_have_more_gold() {
        let gold = ore_of("minecraft:gold_ore");
        assert!(gold.only_in.is_empty() && gold.more_in.iter().any(|b| b == "minecraft:badlands"));
    }
}
