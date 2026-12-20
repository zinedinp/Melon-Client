//! Biomes (vanilla `Biome`): what the server's `minecraft:worldgen/biome`

use serde_json::Value;

use crate::colormap::{self, ColorMaps};
use crate::dimension::{Rgb, as_bool, rgb};
use melon_core::music::{BackgroundMusic, Music};
use miraculix::cast::Cast;

/// `Biome.TemperatureModifier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TemperatureModifier {
    #[default]
    None,
    /// Frozen oceans: patches of colder water.
    Frozen,
}

/// `BiomeSpecialEffects.GrassColorModifier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GrassModifier {
    #[default]
    None,
    DarkForest,
    Swamp,
}

/// What a biome sets of the environment attributes (`minecraft:visual/...`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visuals {
    pub sky_color: Option<Rgb>,
    pub fog_color: Option<Rgb>,
    pub water_fog_color: Option<Rgb>,
    /// The `multiply` modifier swamps put on the water fog's end.
    pub water_fog_end_scale: Option<f32>,
}

/// `minecraft:audio/ambient_sounds` (`AmbientSounds`): a loop, the mood
/// sound of dark places and random additions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AmbientSounds {
    pub loop_sound: Option<String>,
    pub mood: Option<AmbientMood>,
    pub additions: Vec<AmbientAddition>,
}

/// `AmbientMoodSettings`.
#[derive(Clone, Debug, PartialEq)]
pub struct AmbientMood {
    pub sound: String,
    pub tick_delay: i32,
    pub block_search_extent: i32,
    pub offset: f64,
}

/// `AmbientAdditionsSettings`.
#[derive(Clone, Debug, PartialEq)]
pub struct AmbientAddition {
    pub sound: String,
    pub tick_chance: f64,
}

/// A `SoundEvent` in a codec: its id, or an object with `sound_id`.
fn sound_event(value: &Value) -> Option<String> {
    value
        .as_str()
        .or_else(|| value.get("sound_id").and_then(Value::as_str))
        .map(str::to_owned)
}

impl AmbientSounds {
    /// `AmbientMoodSettings.LEGACY_CAVE_SETTINGS`: the overworld's and the
    /// end's mood.
    #[must_use]
    pub fn cave() -> Self {
        Self {
            mood: Some(AmbientMood {
                sound: "minecraft:ambient.cave".to_owned(),
                tick_delay: 6000,
                block_search_extent: 8,
                offset: 2.0,
            }),
            ..Self::default()
        }
    }

    /// The attribute's value; fields a codec requires make a broken entry
    /// count as missing.
    pub fn from_json(value: &Value) -> Option<Self> {
        let mood = match value.get("mood") {
            None => None,
            Some(mood) => Some(AmbientMood {
                sound: sound_event(mood.get("sound")?)?,
                tick_delay: i32::try_from(mood.get("tick_delay")?.as_i64()?).ok()?,
                block_search_extent: i32::try_from(mood.get("block_search_extent")?.as_i64()?)
                    .ok()?,
                offset: mood.get("offset")?.as_f64()?,
            }),
        };
        // `ExtraCodecs.compactListCodec`: one entry, or a list of them.
        let additions = match value.get("additions") {
            None => Vec::new(),
            Some(Value::Array(list)) => list.iter().filter_map(addition).collect(),
            Some(one) => addition(one).into_iter().collect(),
        };
        Some(Self {
            loop_sound: value.get("loop").and_then(sound_event),
            mood,
            additions,
        })
    }
}

/// The `minecraft:audio/background_music` among `attributes`.
pub(crate) fn background_music(attributes: &Value) -> Option<BackgroundMusic> {
    let value = attributes.get("minecraft:audio/background_music")?;
    let music = |key: &str| value.get(key).and_then(music);
    Some(BackgroundMusic {
        default: music("default"),
        creative: music("creative"),
        underwater: music("underwater"),
    })
}

/// `Music.CODEC`.
fn music(value: &Value) -> Option<Music> {
    let delay = |key: &str| i32::try_from(value.get(key)?.as_i64()?).ok();
    let sound = sound_event(value.get("sound")?)?;
    Some(Music {
        sound: sound
            .strip_prefix("minecraft:")
            .unwrap_or(&sound)
            .to_owned()
            .into(),
        min_delay: delay("min_delay")?,
        max_delay: delay("max_delay")?,
        replace_current: value
            .get("replace_current_music")
            .and_then(as_bool)
            .unwrap_or(false),
    })
}

/// The `minecraft:audio/music_volume` among `attributes`.
pub(crate) fn music_volume(attributes: &Value) -> Option<f32> {
    attributes
        .get("minecraft:audio/music_volume")?
        .as_f64()
        .map(Cast::nearest_as::<f32>)
}

fn addition(value: &Value) -> Option<AmbientAddition> {
    Some(AmbientAddition {
        sound: sound_event(value.get("sound")?)?,
        tick_chance: value.get("tick_chance")?.as_f64()?,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Biome {
    pub temperature: f32,
    pub downfall: f32,
    pub temperature_modifier: TemperatureModifier,
    pub has_precipitation: bool,
    /// `BiomeSpecialEffects.waterColor`.
    pub water_color: Rgb,
    /// Colours that replace the temperature-and-downfall colour map.
    pub grass_color: Option<Rgb>,
    pub foliage_color: Option<Rgb>,
    pub dry_foliage_color: Option<Rgb>,
    pub grass_modifier: GrassModifier,
    pub visuals: Visuals,
    /// `minecraft:visual/ambient_particles`.
    pub ambient_particles: Vec<(crate::particle::Kind, f32)>,
    /// `minecraft:audio/ambient_sounds`; `None` leaves the dimension's.
    pub ambient_sounds: Option<AmbientSounds>,
    /// `minecraft:audio/background_music`; `None` leaves the dimension's.
    pub background_music: Option<BackgroundMusic>,
    /// `minecraft:audio/music_volume`; `None` leaves the dimension's.
    pub music_volume: Option<f32>,
}

impl Default for Biome {
    /// Plains: what an unknown biome looks like.
    fn default() -> Self {
        Self {
            temperature: 0.8,
            downfall: 0.4,
            temperature_modifier: TemperatureModifier::None,
            has_precipitation: true,
            water_color: rgb(0x003f_76e4),
            grass_color: None,
            foliage_color: None,
            dry_foliage_color: None,
            grass_modifier: GrassModifier::None,
            visuals: Visuals {
                sky_color: Some(rgb(0x0078_a7ff)),
                ..Visuals::default()
            },
            ambient_particles: Vec::new(),
            ambient_sounds: None,
            background_music: None,
            music_volume: None,
        }
    }
}

impl Biome {
    /// Reads one registry entry as the datapack JSON has it.
    pub fn from_json(json: &Value) -> Self {
        let float = |key: &str, default: f32| {
            json.get(key)
                .and_then(Value::as_f64)
                .map_or(default, Cast::nearest_as::<f32>)
        };
        let effects = json.get("effects");
        let color = |value: Option<&Value>| value.and_then(parse_rgb);
        let effect = |key: &str| color(effects.and_then(|e| e.get(key)));
        let attributes = json.get("attributes");
        let visual = |key: &str| color(attributes.and_then(|a| a.get(key)));
        Self {
            temperature: float("temperature", 0.8),
            downfall: float("downfall", 0.4),
            temperature_modifier: match json.get("temperature_modifier").and_then(Value::as_str) {
                Some("frozen") => TemperatureModifier::Frozen,
                _ => TemperatureModifier::None,
            },
            has_precipitation: json
                .get("has_precipitation")
                .and_then(|v| v.as_bool().or_else(|| v.as_i64().map(|n| n != 0)))
                .unwrap_or(true),
            water_color: effect("water_color").unwrap_or(rgb(0x003f_76e4)),
            grass_color: effect("grass_color"),
            foliage_color: effect("foliage_color"),
            dry_foliage_color: effect("dry_foliage_color"),
            grass_modifier: match effects
                .and_then(|e| e.get("grass_color_modifier"))
                .and_then(Value::as_str)
            {
                Some("dark_forest") => GrassModifier::DarkForest,
                Some("swamp") => GrassModifier::Swamp,
                _ => GrassModifier::None,
            },
            visuals: Visuals {
                sky_color: visual("minecraft:visual/sky_color"),
                fog_color: visual("minecraft:visual/fog_color"),
                water_fog_color: visual("minecraft:visual/water_fog_color"),
                water_fog_end_scale: attributes
                    .and_then(|a| a.get("minecraft:visual/water_fog_end_distance"))
                    .and_then(|v| v.get("argument"))
                    .and_then(Value::as_f64)
                    .map(Cast::nearest_as::<f32>),
            },
            ambient_particles: crate::particle::client::ambient::from_attributes(attributes),
            ambient_sounds: attributes
                .and_then(|a| a.get("minecraft:audio/ambient_sounds"))
                .and_then(AmbientSounds::from_json),
            background_music: attributes.and_then(background_music),
            music_volume: attributes.and_then(music_volume),
        }
    }

    /// `Biome.getGrassColor`: colormap or override, then the modifier.
    pub(crate) fn grass_color_at(&self, maps: &ColorMaps, x: f64, z: f64) -> u32 {
        let base = self.grass_color.map_or_else(
            || maps.grass.get(self.temperature, self.downfall),
            colormap::pack_f32,
        );
        match self.grass_modifier {
            GrassModifier::None => base,
            GrassModifier::DarkForest => colormap::dark_forest(base),
            GrassModifier::Swamp => colormap::swamp_grass(x, z),
        }
    }

    /// `Biome.getFoliageColor`.
    pub(crate) fn foliage_color_at(&self, maps: &ColorMaps) -> u32 {
        self.foliage_color.map_or_else(
            || maps.foliage.get(self.temperature, self.downfall),
            colormap::pack_f32,
        )
    }

    /// `Biome.getDryFoliageColor`.
    pub(crate) fn dry_foliage_color_at(&self, maps: &ColorMaps) -> u32 {
        self.dry_foliage_color.map_or_else(
            || maps.dry_foliage.get(self.temperature, self.downfall),
            colormap::pack_f32,
        )
    }

    /// `Biome.getPrecipitationAt` without the height curve.
    #[must_use]
    pub fn precipitation(&self) -> crate::weather::Precipitation {
        use crate::weather::Precipitation;
        if !self.has_precipitation {
            Precipitation::None
        } else if self.temperature < 0.15 {
            Precipitation::Snow
        } else {
            Precipitation::Rain
        }
    }

    /// `Biome.getWaterColor`.
    pub(crate) fn water_color_packed(&self) -> u32 {
        colormap::pack_f32(self.water_color)
    }
}

fn parse_rgb(value: &Value) -> Option<Rgb> {
    let packed = match value {
        Value::String(text) => u32::from_str_radix(text.trim_start_matches('#'), 16).ok()?,
        Value::Number(n) => (n.as_i64()?).wrapping_as::<u32>(),
        _ => return None,
    };
    Some(rgb(packed & 0x00ff_ffff))
}

/// The biomes the server registered, by registry index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Biomes(Vec<(String, Biome)>);

impl Biomes {
    #[must_use]
    pub fn new(entries: Vec<(String, Biome)>) -> Self {
        Self(entries)
    }

    /// The biome with registry index `id`; an unknown one is plains.
    #[must_use]
    pub fn get(&self, id: u16) -> Biome {
        self.0
            .get(usize::from(id))
            .map_or_default(|(_, biome)| biome.clone())
    }

    /// The registry id of biome `id`, e.g. `minecraft:plains`.
    #[must_use]
    pub fn name(&self, id: u16) -> Option<&str> {
        self.0.get(usize::from(id)).map(|(name, _)| name.as_str())
    }

    /// Borrowed, for sampling many cells without cloning.
    #[must_use]
    pub fn biome(&self, id: u16) -> Option<&Biome> {
        self.0.get(usize::from(id)).map(|(_, biome)| biome)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Biomes in a section: one per block since 26.4 (`Strategy.createForBiomes`).
pub const BIOMES_PER_SECTION: usize = 16 * 16 * 16;

/// A section's biomes: one for all of it, as most are, or per block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SectionBiomes {
    Single(u16),
    Mixed(Box<PackedBiomes>),
}

/// A mixed section's sorted palette and each block's index into it, packed
/// at the fewest of 1, 2, 4, 8 or 16 bits the palette needs: 512 bytes for
/// two biomes, 4 KiB for up to 256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedBiomes {
    palette: Box<[u16]>,
    /// `log2` of the bits per index.
    bits_log2: u32,
    /// `y*256 + z*16 + x`, `PalettedContainer`'s order; low bits first.
    words: Box<[u64]>,
}

impl PackedBiomes {
    /// `ids` holds at least two biomes.
    fn new(ids: &[u16; BIOMES_PER_SECTION]) -> Self {
        let mut palette = Vec::new();
        let mut last = None;
        for &id in ids {
            if last != Some(id) {
                last = Some(id);
                if let Err(at) = palette.binary_search(&id) {
                    palette.insert(at, id);
                }
            }
        }
        let bits = (palette.len() - 1).ilog2() + 1;
        let bits_log2 = bits.next_power_of_two().trailing_zeros();
        let per_word_log2 = 6 - bits_log2;
        let mut words = vec![0u64; BIOMES_PER_SECTION >> per_word_log2].into_boxed_slice();
        let index_of = |id| {
            palette
                .binary_search(&id)
                .unwrap_or_default()
                .wrapping_as::<u64>()
        };
        let mut last = (ids[0], index_of(ids[0]));
        for (i, &id) in ids.iter().enumerate() {
            if last.0 != id {
                last = (id, index_of(id));
            }
            let slot = (i & ((1 << per_word_log2) - 1)) << bits_log2;
            words[i >> per_word_log2] |= last.1 << slot;
        }
        Self {
            palette: palette.into_boxed_slice(),
            bits_log2,
            words,
        }
    }

    #[inline]
    fn get(&self, i: usize) -> u16 {
        let per_word_log2 = 6 - self.bits_log2;
        let word = self.words[i >> per_word_log2];
        let slot = (i & ((1 << per_word_log2) - 1)) << self.bits_log2;
        let mask = (1u64 << (1u32 << self.bits_log2)) - 1;
        self.palette[((word >> slot) & mask).wrapping_as::<usize>()]
    }
}

impl SectionBiomes {
    /// From a decoded container's entries, in its order.
    #[must_use]
    pub fn from_ids(ids: &[u16; BIOMES_PER_SECTION]) -> Self {
        let first = ids[0];
        if ids.iter().all(|&id| id == first) {
            Self::Single(first)
        } else {
            Self::Mixed(Box::new(PackedBiomes::new(ids)))
        }
    }

    /// The biome of section-local block `(x, y, z)`, each `0..16`.
    #[must_use]
    pub fn get(&self, x: usize, y: usize, z: usize) -> u16 {
        match self {
            Self::Single(id) => *id,
            Self::Mixed(packed) => packed.get((y << 8) | (z << 4) | x),
        }
    }
}

/// A chunk column's biomes, bottom section to top.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChunkBiomes {
    pub sections: Vec<SectionBiomes>,
}

impl ChunkBiomes {
    /// A column of one biome, `sections` tall (tests, empty chunks).
    #[must_use]
    pub fn uniform(id: u16, sections: usize) -> Self {
        Self {
            sections: vec![SectionBiomes::Single(id); sections],
        }
    }

    /// `ChunkAccess.getBiome` at block `(x, y, z)`, `y` from the column's
    /// bottom: a `y` outside the column is clamped into it.
    #[must_use]
    pub fn at(&self, x: i32, y: i32, z: i32) -> u16 {
        let Some(top) = (self.sections.len() * 16).checked_sub(1) else {
            return 0;
        };
        let y = y.clamp(0, top.wrapping_as::<i32>()).wrapping_as::<usize>();
        self.sections[y >> 4].get(
            (x & 15).wrapping_as::<usize>(),
            y & 15,
            (z & 15).wrapping_as::<usize>(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_swamp_reads_its_colours_and_water_fog() {
        let swamp = Biome::from_json(&json!({
            "temperature": 0.8, "downfall": 0.9,
            "effects": { "water_color": "#617b64", "foliage_color": "#6a7039",
                         "grass_color_modifier": "swamp" },
            "attributes": {
                "minecraft:visual/sky_color": "#78a7ff",
                "minecraft:visual/water_fog_color": "#232317",
                "minecraft:visual/water_fog_end_distance": { "argument": 0.85, "modifier": "multiply" }
            },
            "has_precipitation": true
        }));
        assert_eq!(swamp.water_color, rgb(0x0061_7b64));
        assert_eq!(swamp.foliage_color, Some(rgb(0x006a_7039)));
        assert_eq!(swamp.grass_modifier, GrassModifier::Swamp);
        assert_eq!(swamp.visuals.water_fog_color, Some(rgb(0x0023_2317)));
        assert_eq!(swamp.visuals.water_fog_end_scale, Some(0.85));
        assert_eq!(swamp.visuals.fog_color, None);
    }

    #[test]
    fn music_reads_its_delays_and_an_empty_one_is_silence() {
        let biome = |attributes: Value| Biome::from_json(&json!({"attributes": attributes}));
        let end = biome(json!({"minecraft:audio/background_music": {"default": {
            "sound": "minecraft:music.end", "min_delay": 6000, "max_delay": 24000,
            "replace_current_music": true}}}));
        let music = end.background_music.unwrap();
        assert_eq!(music.select(true, true), Some(&melon_core::music::END));
        let pale = biome(
            json!({"minecraft:audio/background_music": {}, "minecraft:audio/music_volume": 0.0}),
        );
        assert_eq!(pale.background_music, Some(BackgroundMusic::default()));
        assert_eq!(pale.music_volume, Some(0.0));
        assert_eq!(biome(json!({})).background_music, None);
    }

    #[test]
    fn ambient_sounds_read_their_mood_loop_and_additions() {
        let crimson = json!({
            "attributes": {"minecraft:audio/ambient_sounds": {
                "loop": "minecraft:ambient.crimson_forest.loop",
                "mood": {"sound": "minecraft:ambient.crimson_forest.mood", "tick_delay": 6000,
                         "block_search_extent": 8, "offset": 2.0},
                "additions": {"sound": "minecraft:ambient.crimson_forest.additions", "tick_chance": 0.0111}
            }}
        });
        let sounds = Biome::from_json(&crimson).ambient_sounds.unwrap();
        assert_eq!(
            sounds.loop_sound.as_deref(),
            Some("minecraft:ambient.crimson_forest.loop")
        );
        assert_eq!(sounds.mood.as_ref().unwrap().block_search_extent, 8);
        assert_eq!(sounds.additions.len(), 1);
        assert_eq!(sounds.additions[0].tick_chance, 0.0111);
        // The overworld's, from its dimension type, is the cave mood.
        let overworld = json!({"mood": {"sound": "minecraft:ambient.cave", "tick_delay": 6000,
                                        "block_search_extent": 8, "offset": 2.0}});
        assert_eq!(
            AmbientSounds::from_json(&overworld),
            Some(AmbientSounds::cave())
        );
        // A mood without its required fields leaves the attribute out.
        assert_eq!(
            AmbientSounds::from_json(&json!({"mood": {"sound": "x"}})),
            None
        );
        assert!(Biome::from_json(&json!({})).ambient_sounds.is_none());
    }

    #[test]
    fn a_column_finds_the_biome_of_a_block() {
        let mut ids = [1u16; BIOMES_PER_SECTION];
        ids[9 * 256 + 6 * 16 + 13] = 7;
        let column = ChunkBiomes {
            sections: vec![SectionBiomes::Single(0), SectionBiomes::from_ids(&ids)],
        };
        assert_eq!(column.at(0, 0, 0), 0);
        assert_eq!(column.at(13, 16 + 9, 6), 7);
        assert_eq!(column.at(-3, 16 + 9, 22), 7, "x and z wrap into the chunk");
        assert_eq!(column.at(12, 16 + 9, 6), 1);
        assert_eq!(column.at(13, 16 + 8, 6), 1);
        assert_eq!(column.at(13, 500, 6), 1, "above the top: its top block");
        assert_eq!(
            column.at(13, -7, 6),
            0,
            "below the bottom: its bottom block"
        );
        assert_eq!(
            SectionBiomes::from_ids(&[4; BIOMES_PER_SECTION]),
            SectionBiomes::Single(4)
        );
        assert_eq!(ChunkBiomes::default().at(0, 0, 0), 0);
    }

    #[test]
    fn mixed_sections_pack_indices_at_the_palettes_width() {
        assert_eq!(std::mem::size_of::<SectionBiomes>(), 16);
        for (distinct, bits) in [(2, 1), (3, 2), (4, 2), (5, 4), (16, 4), (17, 8), (256, 8)] {
            let ids: [u16; BIOMES_PER_SECTION] =
                std::array::from_fn(|i| (i % distinct).wrapping_as::<u16>() * 3 + 100);
            let SectionBiomes::Mixed(packed) = SectionBiomes::from_ids(&ids) else {
                panic!("{distinct} biomes are mixed");
            };
            assert_eq!(packed.palette.len(), distinct);
            assert_eq!(packed.words.len() * 64, BIOMES_PER_SECTION * bits);
            for (i, &id) in ids.iter().enumerate() {
                assert_eq!(packed.get(i), id, "{distinct} biomes, entry {i}");
            }
        }
        let wide: [u16; BIOMES_PER_SECTION] =
            std::array::from_fn(|i| (BIOMES_PER_SECTION - i).wrapping_as::<u16>());
        let section = SectionBiomes::from_ids(&wide);
        for (i, &id) in wide.iter().enumerate() {
            assert_eq!(section.get(i & 15, i >> 8, (i >> 4) & 15), id);
        }
    }
}
