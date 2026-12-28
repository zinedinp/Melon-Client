//! Chunks arriving and leaving, and which light sections each keeps.

use std::sync::Arc;

use super::{AROUND, Level};
use crate::block_entity;
use crate::chunk::{Chunk, SlotMask};
use crate::culling::visgraph::VisibilitySet;
use crate::dimension::DimensionType;
use crate::head_profile::{HeadProfile, is_player_head};
use crate::operator_block::OperatorBlock;
use crate::particle::client::block_name;
use crate::sign::Sign;
use crate::ticker::Ticker;
use miraculix::cast::Cast;

pub(super) struct LoadedChunk {
    /// Shared with mesh jobs in flight; a block change copies it if one holds it.
    pub(super) chunk: Arc<Chunk>,
    /// What can be seen through each section, bottom to top.
    pub(super) visibility: Vec<VisibilitySet>,
    /// World positions of the blocks a block entity renderer draws.
    pub(super) block_entities: Vec<[i32; 3]>,
    /// The player heads with a profile, by world position.
    pub(super) heads: Vec<([i32; 3], HeadProfile)>,
    /// The signs the server told of, by world position.
    pub(super) signs: Vec<([i32; 3], Sign)>,
    /// The structure and jigsaw blocks the server told of, by world position.
    pub(super) operator_blocks: Vec<([i32; 3], OperatorBlock)>,
    /// The blocks with a client ticker but nothing drawn.
    pub(super) tickers: Vec<Ticker>,
}

impl LoadedChunk {
    /// Takes the chunk's [`ChunkScan`](crate::chunk::ChunkScan); its block
    /// entities are made at game time `now`.
    pub(super) fn new(mut chunk: Chunk, now: i64) -> Self {
        let mut scan = std::mem::take(&mut chunk.scan);
        let tickers = scan
            .tickers
            .iter()
            .map(|&pos| {
                let vault = scan
                    .vaults
                    .iter()
                    .position(|(p, _)| *p == pos)
                    .map(|i| scan.vaults.swap_remove(i).1);
                let spawner = scan
                    .spawners
                    .iter()
                    .position(|(p, _)| *p == pos)
                    .map(|i| scan.spawners.swap_remove(i).1);
                Ticker {
                    pos,
                    since: now,
                    vault: vault.unwrap_or_default(),
                    spawner: spawner.unwrap_or_default(),
                }
            })
            .collect();
        Self {
            visibility: vec![VisibilitySet::ALL; chunk.sections.len()],
            chunk: Arc::new(chunk),
            block_entities: scan.block_entities,
            heads: scan.heads,
            signs: scan.signs,
            operator_blocks: scan.operator_blocks,
            tickers,
        }
    }

    /// Whether it has block entities, heads, signs or structure boxes to draw, or
    /// blocks that tick.
    pub(super) fn furnished(&self) -> bool {
        !self.block_entities.is_empty()
            || !self.heads.is_empty()
            || !self.signs.is_empty()
            || !self.operator_blocks.is_empty()
            || !self.tickers.is_empty()
    }

    /// Keeps the block entity positions up to date for one block that
    /// changed at game time `now`.
    pub(super) fn block_changed(&mut self, pos: [i32; 3], (old, new): (u16, u16), now: i64) {
        if block_entity::kind_of(old).is_some() {
            self.block_entities.retain(|&p| p != pos);
        }
        if is_player_head(old) {
            self.heads.retain(|&(p, _)| p != pos);
        }
        // A turned sign keeps its text, another block doesn't.
        if !self.signs.is_empty() && block_name(old) != block_name(new) {
            self.signs.retain(|&(p, _)| p != pos);
        }
        // Nor does a structure block whose mode changed lose what it holds.
        if !self.operator_blocks.is_empty() && block_name(old) != block_name(new) {
            self.operator_blocks.retain(|&(p, _)| p != pos);
        }
        if block_entity::kind_of(new).is_some() {
            self.block_entities.push(pos);
        }
        // `LevelChunk.setBlockState`: the same block keeps its block entity.
        let tickers = &*block_entity::TICKER_STATES;
        if tickers.contains(old) && block_name(old) != block_name(new) {
            self.tickers.retain(|t| t.pos != pos);
        }
        if tickers.contains(new) && !self.tickers.iter().any(|t| t.pos == pos) {
            self.tickers.push(Ticker {
                pos,
                since: now,
                vault: crate::ticker::VaultShared::default(),
                spawner: crate::spawner::Spawner::default(),
            });
        }
    }
}

impl Level {
    /// A chunk arrived.
    pub fn insert(&mut self, mut chunk: Chunk) {
        if chunk.height != self.height {
            return;
        }
        if !self.has_skylight {
            Arc::make_mut(&mut chunk.light).disable_skylight();
        }
        let key = (chunk.x, chunk.z);
        self.remove(key.0, key.1);
        let sections = chunk.sections.len();
        let loaded = LoadedChunk::new(chunk, self.game_time);
        if loaded.furnished() {
            self.furnished.push(key);
        }
        self.chunks.insert(key, loaded);
        self.meshing.added(key, sections);
        self.meshing.queue_around(key, &AROUND);
        self.refresh_stored(key);
        for (dx, dz) in AROUND {
            self.refresh_stored((key.0 + dx, key.1 + dz));
        }
        self.revision += 1;
    }

    /// A chunk was unloaded. Whether it was there.
    pub fn remove(&mut self, x: i32, z: i32) -> bool {
        let Some(loaded) = self.chunks.remove(&(x, z)) else {
            return false;
        };
        if loaded.furnished() || self.furnished.contains(&(x, z)) {
            self.furnished.retain(|&key| key != (x, z));
        }
        self.meshing.removed((x, z));
        self.meshing.queue_around((x, z), &AROUND[..4]);
        for (dx, dz) in AROUND {
            self.refresh_stored((x + dx, z + dz));
        }
        self.revision += 1;
        true
    }

    /// Which light sections of column `key` vanilla keeps a layer for
    /// (`LayerLightSectionStorage.storingLightForSection`): those of a
    /// section with blocks and its 26 neighbours, in the columns loaded
    /// (`updateSectionStatus` from `ClientPacketListener.enableChunkLight`
    /// and block changes).
    pub(super) fn refresh_stored(&mut self, key: (i32, i32)) {
        let Some(loaded) = self.chunks.get(&key) else {
            return;
        };
        let mut blocks = SlotMask::default();
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(around) = self.chunks.get(&(key.0 + dx, key.1 + dz)) {
                    blocks = blocks.or(SlotMask::with_blocks(&around.chunk.non_empty));
                }
            }
        }
        let stored = blocks.spread(self.height.light_sections());
        if loaded.chunk.light.stored() == stored {
            return;
        }
        let Some(loaded) = self.chunks.get_mut(&key) else {
            return;
        };
        let changed = Arc::make_mut(&mut Arc::make_mut(&mut loaded.chunk).light).set_stored(stored);
        self.queue_light_changed(key, changed);
    }

    /// Remeshes what reads the light sections `changed` of column `key`:
    /// those sections and the ones beside them, in the columns around
    /// (smooth light and culled faces read across).
    pub(super) fn queue_light_changed(&mut self, key: (i32, i32), changed: SlotMask) {
        let sections = self.height.sections().wrapping_as::<i32>();
        let mut rows = SlotMask::default();
        for slot in changed.iter_down() {
            // Light section `slot` is world section `slot - 1`.
            for s in slot.wrapping_as::<i32>() - 2..=slot.wrapping_as::<i32>() {
                if (0..sections).contains(&s) {
                    rows.set(s.wrapping_as::<usize>());
                }
            }
        }
        for s in rows.iter_down() {
            let s = s.wrapping_as::<i32>();
            for dz in -1..=1 {
                for dx in -1..=1 {
                    self.meshing.queue((key.0 + dx, s, key.1 + dz), false);
                }
            }
        }
    }

    /// Drops every chunk. Call when leaving the world.
    pub fn clear(&mut self) {
        self.chunks.clear();
        self.furnished.clear();
        self.meshing.clear();
        self.revision += 1;
    }

    /// A level of another dimension, as vanilla's respawn makes a new one.
    pub fn set_dimension(&mut self, dimension: &DimensionType) {
        self.clear();
        self.height = dimension.height;
        self.has_skylight = dimension.has_skylight;
        self.cardinal = dimension.cardinal_light.relative();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::Section;
    use crate::dimension::Height;
    use crate::level::test_util::nether_chunk;

    /// The chunks walked for block entities follow loads, unloads and
    /// edits: each listed once, none of an unloaded chunk.
    #[test]
    fn block_entities_follow_their_chunks() {
        let column = |x, z| Chunk::new(x, z, (0..24).map(|_| Section::empty()).collect());
        let chest = pumpkin_data::Block::CHEST.default_state.id.as_u16();
        let mut level = Level::default();
        level.insert(column(0, 0));
        level.insert(column(1, 0));
        level.set_block([1, 64, 2], chest, false);
        level.set_block([1, 64, 2], 0, false);
        level.set_block([1, 64, 2], chest, false);
        level.set_block([20, 64, 2], chest, false);
        let mut all: Vec<_> = level.block_entities().collect();
        all.sort_unstable();
        assert_eq!(all, vec![[1, 64, 2], [20, 64, 2]]);
        level.remove(1, 0);
        assert_eq!(level.block_entities().collect::<Vec<_>>(), vec![[1, 64, 2]]);
        level.insert(column(0, 0));
        assert_eq!(level.block_entities().count(), 0);
        assert_eq!(level.furnished, [] as [(i32, i32); 0]);
    }

    /// A sign keeps its text while it turns and loses it with its block.
    #[test]
    fn a_signs_text_goes_with_its_block() {
        use pumpkin_data::Block;
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let pos = [1, 64, 2];
        let sign = Block::OAK_SIGN.default_state.id.as_u16();
        level.set_sign(pos, Sign::default());
        assert_eq!(level.signs().count(), 0, "no sign there yet");
        level.set_block(pos, sign, false);
        level.set_sign(pos, Sign::default());
        level.set_block(pos, sign + 2, false);
        assert!(level.sign(pos).is_some());
        level.set_block(pos, Block::BIRCH_SIGN.default_state.id.as_u16(), false);
        assert!(level.sign(pos).is_none());
    }

    /// A structure block keeps what it holds as its mode changes and loses it
    /// with its block; before the server says more it is as placed.
    #[test]
    fn what_a_structure_block_holds_goes_with_it() {
        use crate::operator_block::structure::StructureBlock;
        use pumpkin_data::Block;
        let mut level = Level::default();
        let sections = (0..24).map(|_| Section::empty()).collect();
        level.insert(Chunk::new(0, 0, sections));
        let (pos, states) = ([1, 64, 2], Block::STRUCTURE_BLOCK.states);
        let [save, load] = [0, 1].map(|i| states[i].id.as_u16());
        let held = OperatorBlock::Structure(StructureBlock {
            name: "melon:hut".into(),
            ..StructureBlock::placed(save)
        });
        level.set_operator_block(pos, held.clone());
        assert_eq!(level.operator_block(pos), None, "no such block there yet");
        level.set_block(pos, save, false);
        assert_eq!(level.operator_block(pos), OperatorBlock::placed(save));
        level.set_operator_block(pos, held.clone());
        level.set_block(pos, load, false);
        assert_eq!(level.operator_block(pos), Some(held));
        assert_eq!(level.operator_blocks().count(), 1);
        let jigsaw = Block::JIGSAW.default_state.id.as_u16();
        level.set_block(pos, jigsaw, false);
        assert_eq!(level.operator_block(pos), OperatorBlock::placed(jigsaw));
        assert_eq!(level.operator_blocks().count(), 0);
    }

    /// A section keeps its layer while a neighbouring column holds blocks
    /// beside it, and loses it (reading the sky above) when that unloads.
    #[test]
    fn neighbours_decide_which_sections_keep_light() {
        let mut level = Level::default();
        let air = |x| Chunk::new(x, 0, (0..24).map(|_| Section::empty()).collect());
        level.insert(air(0));
        assert!(level.apply_light(
            0,
            0,
            &crate::chunk::LightUpdate {
                empty_sky_mask: vec![1 << 9],
                ..crate::chunk::LightUpdate::default()
            },
        ));
        assert_eq!(level.light_at(15, 70, 5), (0, 15), "held back");
        let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
        sections[8].set(Section::index_of_block(0, 64, 0), 1);
        level.insert(Chunk::new(1, 0, sections));
        assert_eq!(level.light_at(15, 70, 5), (0, 0), "kept now: takes it");
        level.remove(1, 0);
        assert_eq!(level.light_at(15, 70, 5), (0, 15));
    }

    #[test]
    fn chunks_of_another_dimension_are_not_taken() {
        let mut level = Level::default();
        level.insert(nether_chunk(0, 0));
        assert_eq!(level.chunk_count(), 0);
        level.set_dimension(&DimensionType::nether());
        level.insert(nether_chunk(0, 0));
        assert_eq!(level.chunk_count(), 1);
        level.set_dimension(&DimensionType::overworld());
        assert_eq!(level.chunk_count(), 0);
        assert_eq!(level.height(), (-64, 24));
    }

    #[test]
    fn a_nether_chunk_keeps_no_sky_light_even_if_the_server_sends_it() {
        let mut level = Level::default();
        level.set_dimension(&DimensionType::nether());
        let height = Height::NETHER;
        let chunk =
            nether_chunk(0, 0).with_light(crate::chunk::ChunkLight::filled_sky_in(height, 15));
        assert_eq!(chunk.light.at(3, 70, 5), (0, 15));
        level.insert(chunk);
        assert_eq!(level.light_at(3, 70, 5), (0, 0));
        let mut level = Level::default();
        level.insert(
            Chunk::new(0, 0, (0..24).map(|_| Section::empty()).collect())
                .with_light(crate::chunk::ChunkLight::filled_sky(15)),
        );
        assert_eq!(level.light_at(3, 70, 5), (0, 15));
    }
}
