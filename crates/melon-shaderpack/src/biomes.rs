//! The format's biome uniforms: `biome` as an id the pack compares with
//! `BIOME_<NAME>`, and `biome_precipitation` with `PPT_NONE`, `PPT_RAIN`
//! and `PPT_SNOW`.
//!
//! A vanilla biome's id is its place in vanilla's `Biomes`, whatever order
//! the server registers them in, so packs that write the numbers keep
//! working; other biomes come after.

use miraculix::cast::Cast;

/// Vanilla's biomes in the order `Biomes` declares them.
pub const VANILLA: &[&str] = &[
    "the_void",
    "plains",
    "sunflower_plains",
    "snowy_plains",
    "ice_spikes",
    "desert",
    "swamp",
    "mangrove_swamp",
    "forest",
    "flower_forest",
    "birch_forest",
    "dappled_forest",
    "dark_forest",
    "pale_garden",
    "old_growth_birch_forest",
    "old_growth_pine_taiga",
    "old_growth_spruce_taiga",
    "taiga",
    "snowy_taiga",
    "savanna",
    "savanna_plateau",
    "windswept_hills",
    "windswept_gravelly_hills",
    "windswept_forest",
    "windswept_savanna",
    "jungle",
    "sparse_jungle",
    "bamboo_jungle",
    "badlands",
    "eroded_badlands",
    "wooded_badlands",
    "meadow",
    "cherry_grove",
    "grove",
    "snowy_slopes",
    "frozen_peaks",
    "jagged_peaks",
    "stony_peaks",
    "river",
    "frozen_river",
    "beach",
    "snowy_beach",
    "stony_shore",
    "warm_ocean",
    "lukewarm_ocean",
    "deep_lukewarm_ocean",
    "ocean",
    "deep_ocean",
    "cold_ocean",
    "deep_cold_ocean",
    "frozen_ocean",
    "deep_frozen_ocean",
    "mushroom_fields",
    "dripstone_caves",
    "lush_caves",
    "deep_dark",
    "sulfur_caves",
    "nether_wastes",
    "warped_forest",
    "crimson_forest",
    "soul_sand_valley",
    "basalt_deltas",
    "the_end",
    "end_highlands",
    "end_midlands",
    "small_end_islands",
    "end_barrens",
];

/// The `biome` id of a registered biome: `name` (`minecraft:plains`) and
/// its registry index.
#[must_use]
pub fn id(name: &str, index: u16) -> i32 {
    name.strip_prefix("minecraft:")
        .and_then(|path| VANILLA.iter().position(|v| *v == path))
        .unwrap_or(VANILLA.len() + usize::from(index))
        .wrapping_as::<i32>()
}

/// `biome_precipitation`'s values.
pub const PPT_NONE: i32 = 0;
pub const PPT_RAIN: i32 = 1;
pub const PPT_SNOW: i32 = 2;

/// A constant an expression may read. A `BIOME_` name vanilla doesn't
/// have reads -1, which no biome is: the pack's other names still match.
#[must_use]
pub fn constant(name: &str) -> Option<f64> {
    if let Some(biome) = name.strip_prefix("BIOME_") {
        let id = VANILLA
            .iter()
            .position(|v| v.eq_ignore_ascii_case(biome))
            .map_or(-1, miraculix::cast::Cast::wrapping_as::<i32>);
        return Some(f64::from(id));
    }
    let value = match name {
        "PPT_NONE" => PPT_NONE,
        "PPT_RAIN" => PPT_RAIN,
        "PPT_SNOW" => PPT_SNOW,
        _ => return None,
    };
    Some(f64::from(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_biomes_keep_their_place_in_biomes() {
        assert_eq!(id("minecraft:the_void", 40), 0);
        assert_eq!(id("minecraft:plains", 7), 1);
        assert_eq!(id("minecraft:swamp", 0), 6);
        assert_eq!(
            id("minecraft:end_barrens", 0),
            VANILLA.len().wrapping_as::<i32>() - 1
        );
        assert_eq!(id("mod:glade", 3), VANILLA.len().wrapping_as::<i32>() + 3);
    }

    #[test]
    fn constants_name_biomes_and_precipitation() {
        assert_eq!(constant("BIOME_PLAINS"), Some(1.0));
        assert_eq!(
            constant("BIOME_SOUL_SAND_VALLEY"),
            Some(f64::from(id("minecraft:soul_sand_valley", 0)))
        );
        assert_eq!(constant("BIOME_ICE_CAVES"), Some(-1.0));
        assert_eq!(constant("PPT_SNOW"), Some(2.0));
        assert_eq!(constant("rainStrength"), None);
    }
}
