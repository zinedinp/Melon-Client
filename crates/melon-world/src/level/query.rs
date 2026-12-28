//! Read-only lookups: the dimension, blocks, biomes, light and what to draw.

use super::{Level, LoadedChunk};
use crate::chunk::Section;
use crate::dimension::Height;
use crate::head_profile::HeadProfile;
use crate::operator_block::OperatorBlock;
use crate::sign::Sign;
use crate::ticker::Ticker;
use melon_core::math::section_coord;
use miraculix::cast::Cast;

impl Level {
    /// Where the world starts and how many sections it has from there.
    #[must_use]
    pub fn height(&self) -> (i32, i32) {
        (
            self.height.min_y,
            self.height.sections().wrapping_as::<i32>(),
        )
    }

    /// The dimension's height.
    #[must_use]
    pub fn world_height(&self) -> Height {
        self.height
    }

    /// Whether the dimension has sky light (`DimensionType.hasSkyLight`).
    #[must_use]
    pub fn has_skylight(&self) -> bool {
        self.has_skylight
    }

    fn furnished_chunks(&self) -> impl Iterator<Item = &LoadedChunk> + '_ {
        self.furnished.iter().filter_map(|key| self.chunks.get(key))
    }

    /// Every loaded player head with a profile.
    pub fn heads(&self) -> impl Iterator<Item = ([i32; 3], &HeadProfile)> + '_ {
        self.furnished_chunks()
            .flat_map(|loaded| loaded.heads.iter().map(|(pos, profile)| (*pos, profile)))
    }

    /// Every loaded sign the server told of.
    pub fn signs(&self) -> impl Iterator<Item = ([i32; 3], &Sign)> + '_ {
        self.furnished_chunks()
            .flat_map(|loaded| loaded.signs.iter().map(|(pos, sign)| (*pos, sign)))
    }

    /// Every loaded structure and jigsaw block the server told of.
    pub fn operator_blocks(&self) -> impl Iterator<Item = ([i32; 3], &OperatorBlock)> + '_ {
        self.furnished_chunks().flat_map(|loaded| {
            loaded
                .operator_blocks
                .iter()
                .map(|(pos, held)| (*pos, held))
        })
    }

    /// The block entity positions of every loaded chunk.
    pub fn block_entities(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.furnished_chunks()
            .flat_map(|loaded| loaded.block_entities.iter().copied())
    }

    /// The blocks with a client ticker but nothing drawn
    /// ([`crate::block_entity::TICKER_STATES`]).
    pub fn tickers(&self) -> impl Iterator<Item = &Ticker> + '_ {
        self.furnished_chunks()
            .flat_map(|loaded| loaded.tickers.iter())
    }

    /// The block entity with a client ticker at `pos` (`getBlockEntity`).
    #[must_use]
    pub fn ticker(&self, [x, y, z]: [i32; 3]) -> Option<&Ticker> {
        let loaded = self.chunks.get(&(section_coord(x), section_coord(z)))?;
        loaded.tickers.iter().find(|t| t.pos == [x, y, z])
    }

    /// The game time as the game last told ([`Self::set_game_time`]).
    #[must_use]
    pub fn game_time(&self) -> i64 {
        self.game_time
    }

    /// `Level.getGameTime`, for the block entities made from now on.
    pub fn set_game_time(&mut self, time: i64) {
        self.game_time = time;
    }

    #[must_use]
    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Whether the chunk holding world column `(x, z)` has arrived.
    #[must_use]
    pub fn is_loaded_at(&self, x: i32, z: i32) -> bool {
        self.chunks
            .contains_key(&(section_coord(x), section_coord(z)))
    }

    /// The block-state ID at a world position.
    #[must_use]
    pub fn block_state(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        let loaded = self.chunks.get(&(section_coord(x), section_coord(z)))?;
        let Some(section) = usize::try_from(section_coord(y - self.height.min_y))
            .ok()
            .and_then(|s| loaded.chunk.sections.get(s))
        else {
            return Some(0);
        };
        Some(section.get(Section::index_of_block(x, y, z)))
    }

    /// `LevelReader.getBiome`: the registry index of the biome the chunk
    /// stores for the block, `None` while the chunk isn't loaded.
    #[must_use]
    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        let loaded = self.chunks.get(&(section_coord(x), section_coord(z)))?;
        Some(loaded.chunk.biomes.at(x, y - self.height.min_y, z))
    }

    /// Approximate `Heightmap.Types.MOTION_BLOCKING`.
    #[must_use]
    pub fn motion_blocking_height(&self, x: i32, z: i32) -> i32 {
        self.height_where(x, z, crate::block::state_flags::is_drawn)
    }

    /// `Heightmap.Types.WORLD_SURFACE`: over the highest block that isn't air.
    #[must_use]
    pub fn world_surface_height(&self, x: i32, z: i32) -> i32 {
        self.height_where(x, z, |id| {
            pumpkin_data::BlockStateId::new(id).is_some_and(|s| !s.is_air())
        })
    }

    /// `Heightmap.Types.MOTION_BLOCKING_NO_LEAVES`: over the highest block
    /// that `blocksMotion` or holds a fluid, leaves left out.
    #[must_use]
    pub fn motion_blocking_no_leaves_height(&self, x: i32, z: i32) -> i32 {
        self.height_where(x, z, |id| {
            let Some(state) = pumpkin_data::BlockStateId::new(id) else {
                return false;
            };
            let block = state.to_block();
            let blocks_motion = state.to_state().is_solid()
                && block.id != pumpkin_data::Block::COBWEB.id
                && block.id != pumpkin_data::Block::BAMBOO_SAPLING.id;
            (blocks_motion || crate::fluid::fluid_of(id).is_some())
                && !crate::block::state_flags::is_leaves(id)
        })
    }

    /// One over the highest block of the column at `(x, z)` that `counts`,
    /// the bottom of the world for none or where nothing is loaded.
    fn height_where(&self, x: i32, z: i32, counts: impl Fn(u16) -> bool) -> i32 {
        let (min_y, sections) = self.height();
        let Some(loaded) = self.chunks.get(&(section_coord(x), section_coord(z))) else {
            return min_y;
        };
        for (s, section) in loaded
            .chunk
            .sections
            .iter()
            .enumerate()
            .take(sections.max(0).wrapping_as::<usize>())
            .rev()
        {
            let base = min_y + s.wrapping_as::<i32>() * 16;
            for y in (base..base + 16).rev() {
                let id = section.get(Section::index_of_block(x, y, z));
                if counts(id) {
                    return y + 1;
                }
            }
        }
        min_y
    }

    /// `LayerLightSectionStorage.SectionType.display` for the light section
    /// at section coordinates `(x, y, z)` (`y` in world sections): `"0"`
    /// light kept and blocks in it, `"1"` light kept only, `"2"` neither.
    /// Melon keeps no light for a section that is dark all through, so a
    /// dark section reads as empty where vanilla keeps its zeros.
    #[must_use]
    pub fn light_section_type(&self, sky: bool, (x, y, z): (i32, i32, i32)) -> &'static str {
        let Some(loaded) = self.chunks.get(&(x, z)) else {
            return "2";
        };
        let chunk = &loaded.chunk;
        let light = &chunk.light;
        let slot = y - (light.min_y() >> 4);
        let layer = if sky { &light.sky } else { &light.block };
        let has_light = usize::try_from(slot)
            .ok()
            .and_then(|i| layer.get(i))
            .is_some_and(|l| {
                matches!(
                    l,
                    crate::chunk::LightSection::Data(_) | crate::chunk::LightSection::Uniform(_)
                )
            });
        if !has_light {
            return "2";
        }
        let blocks = usize::try_from(y - (self.height.min_y >> 4))
            .ok()
            .and_then(|i| chunk.sections.get(i))
            .is_some_and(|section| !section.is_empty());
        if blocks { "0" } else { "1" }
    }

    /// Block and sky light at a world position, `(0, 0)` if the column isn't loaded.
    #[must_use]
    pub fn light_at(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        self.chunks
            .get(&(section_coord(x), section_coord(z)))
            .map_or((0, 0), |loaded| loaded.chunk.light.at(x, y, z))
    }
}
