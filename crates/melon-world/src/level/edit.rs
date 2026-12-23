//! Changes to loaded chunks: blocks, light, biomes, player heads and signs.

use std::sync::Arc;

use super::{AROUND, Level};
use crate::chunk::{LightUpdate, Section};
use crate::head_profile::{HeadProfile, is_player_head};
use crate::section::is_air;
use crate::sign::{Sign, is_sign};
use melon_core::math::{SectionSet, section_coord, section_relative};

impl Level {
    /// Sets one block, as `ClientboundBlockUpdatePacket` says or the player did.
    pub fn set_block(&mut self, [x, y, z]: [i32; 3], state: u16, from_player: bool) -> Option<u16> {
        let key = (section_coord(x), section_coord(z));
        // Whether the section went from air only to blocks or back
        // (`updateSectionStatus`, before the light is checked).
        let mut status_changed = false;
        let old = {
            let loaded = self.chunks.get_mut(&key)?;
            let s = usize::try_from(section_coord(y - self.height.min_y)).ok()?;
            let index = Section::index_of_block(x, y, z);
            let old = loaded.chunk.sections.get(s)?.get(index);
            if old == state {
                return Some(old);
            }
            let chunk = Arc::make_mut(&mut loaded.chunk);
            Arc::make_mut(&mut chunk.sections[s]).set(index, state);
            // `LevelChunkSection.setBlockState`'s count of blocks other than air.
            let emptied = match (is_air(old), is_air(state)) {
                (true, false) => chunk.non_empty.get_mut(s).map(|n| {
                    *n = n.saturating_add(1);
                    *n == 1
                }),
                (false, true) => chunk.non_empty.get_mut(s).map(|n| {
                    *n = n.saturating_sub(1);
                    *n == 0
                }),
                _ => None,
            };
            loaded.block_changed([x, y, z], (old, state), self.game_time);
            if emptied == Some(true) {
                status_changed = true;
            }
            if loaded.furnished() && !self.furnished.contains(&key) {
                self.furnished.push(key);
            }
            old
        };
        if status_changed {
            self.refresh_stored(key);
            for (dx, dz) in AROUND {
                self.refresh_stored((key.0 + dx, key.1 + dz));
            }
        }
        for pos in self.update_light([x, y, z], old, state) {
            self.meshing.queue(pos, false);
        }
        let mut around = SectionSet::default();
        sections_around([x, y, z], self.height.min_y, &mut around);
        for pos in around {
            self.meshing.queue(pos, from_player);
        }
        self.revision += 1;
        Some(old)
    }

    /// `ClientboundLightUpdatePacket`.
    pub fn apply_light(&mut self, x: i32, z: i32, update: &LightUpdate) -> bool {
        let Some(loaded) = self.chunks.get_mut(&(x, z)) else {
            return false;
        };
        let changed = Arc::make_mut(&mut Arc::make_mut(&mut loaded.chunk).light).apply(update);
        // `setSectionDirtyWithNeighbors` for each section it named.
        self.queue_light_changed((x, z), changed);
        self.revision += 1;
        true
    }

    /// `ClientChunkCache.replaceBiomes`.
    pub fn replace_biomes(&mut self, x: i32, z: i32, biomes: crate::biome::ChunkBiomes) -> bool {
        let Some(loaded) = self.chunks.get_mut(&(x, z)) else {
            return false;
        };
        Arc::make_mut(&mut loaded.chunk).biomes = Arc::new(biomes);
        self.meshing.queue_column((x, z));
        self.meshing.queue_around((x, z), &AROUND);
        self.revision += 1;
        true
    }

    /// `ClientboundBlockEntityDataPacket` for a player head.
    pub fn set_head(&mut self, [x, y, z]: [i32; 3], profile: Option<HeadProfile>) {
        if !self.block_state(x, y, z).is_some_and(is_player_head) {
            return;
        }
        let Some(loaded) = self.chunks.get_mut(&(section_coord(x), section_coord(z))) else {
            return;
        };
        let pos = [x, y, z];
        let old = loaded.heads.iter().position(|&(p, _)| p == pos);
        if old.map(|i| &loaded.heads[i].1) == profile.as_ref() {
            return;
        }
        if let Some(i) = old {
            loaded.heads.swap_remove(i);
        }
        if let Some(profile) = profile {
            loaded.heads.push((pos, profile));
            let key = (section_coord(x), section_coord(z));
            if !self.furnished.contains(&key) {
                self.furnished.push(key);
            }
        }
        self.revision += 1;
    }

    /// The profile of the player head at `pos`, if it names one.
    #[must_use]
    pub fn head_profile(&self, [x, y, z]: [i32; 3]) -> Option<&HeadProfile> {
        let loaded = self.chunks.get(&(section_coord(x), section_coord(z)))?;
        loaded
            .heads
            .iter()
            .find(|(p, _)| *p == [x, y, z])
            .map(|(_, profile)| profile)
    }

    /// `ClientboundBlockEntityDataPacket` for a sign, or the text the player types on it.
    pub fn set_sign(&mut self, [x, y, z]: [i32; 3], sign: Sign) {
        if !self.block_state(x, y, z).is_some_and(is_sign) {
            return;
        }
        let key = (section_coord(x), section_coord(z));
        let Some(loaded) = self.chunks.get_mut(&key) else {
            return;
        };
        match loaded.signs.iter_mut().find(|(p, _)| *p == [x, y, z]) {
            Some((_, old)) => *old = sign,
            None => loaded.signs.push(([x, y, z], sign)),
        }
        if !self.furnished.contains(&key) {
            self.furnished.push(key);
        }
    }

    /// `ClientboundBlockEntityDataPacket` for a vault: its `shared_data`
    /// (`VaultSharedData.set`).
    pub fn set_vault_shared(&mut self, [x, y, z]: [i32; 3], shared: crate::ticker::VaultShared) {
        if !self
            .block_state(x, y, z)
            .is_some_and(crate::ticker::is_vault)
        {
            return;
        }
        let Some(loaded) = self.chunks.get_mut(&(section_coord(x), section_coord(z))) else {
            return;
        };
        if let Some(vault) = loaded.tickers.iter_mut().find(|t| t.pos == [x, y, z]) {
            vault.vault = shared;
        }
    }

    /// The sign at `pos`, if the server told of it.
    #[must_use]
    pub fn sign(&self, [x, y, z]: [i32; 3]) -> Option<&Sign> {
        let loaded = self.chunks.get(&(section_coord(x), section_coord(z)))?;
        loaded
            .signs
            .iter()
            .find(|(p, _)| *p == [x, y, z])
            .map(|(_, sign)| sign)
    }
}

/// Adds the sections of the 3×3×3 blocks around `pos` to `out`.
pub(super) fn sections_around([x, y, z]: [i32; 3], min_y: i32, out: &mut SectionSet) {
    let span = |coord: i32| {
        let section = section_coord(coord);
        let local = section_relative(coord);
        let low = if local == 0 { section - 1 } else { section };
        let high = if local == 15 { section + 1 } else { section };
        low..=high
    };
    for sx in span(x) {
        for sy in span(y - min_y) {
            for sz in span(z) {
                out.insert((sx, sy, sz));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, Section};
    use crate::dimension::{DimensionType, Height};
    use crate::level::test_util::nether_chunk;

    #[test]
    fn a_vault_keeps_its_block_entity_through_its_own_state_changes() {
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let states = pumpkin_data::Block::VAULT.states;
        let (a, b) = (states[0].id.as_u16(), states[1].id.as_u16());
        let pos = [1, 64, 2];
        level.set_game_time(5);
        level.set_block(pos, a, false);
        let shown = crate::ticker::VaultShared {
            display_item: true,
            ..Default::default()
        };
        level.set_vault_shared(pos, shown);
        level.set_game_time(9);
        level.set_block(pos, b, false);
        let kept = level.tickers().collect::<Vec<_>>();
        assert_eq!(
            (kept.len(), kept[0].since, kept[0].vault.display_item),
            (1, 5, true)
        );
        level.set_block(pos, 1, false);
        level.set_block(pos, a, false);
        let fresh = level.tickers().collect::<Vec<_>>();
        assert_eq!(
            (fresh.len(), fresh[0].since, fresh[0].vault.display_item),
            (1, 9, false)
        );
    }

    #[test]
    fn set_block_changes_the_block_and_reports_the_old_one() {
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        let revision = level.revision();
        assert_eq!(level.set_block([3, 70, 5], 1, false), Some(0));
        assert_eq!(level.block_state(3, 70, 5), Some(1));
        assert!(level.revision() > revision);
        assert_eq!(level.set_block([100, 70, 5], 1, false), None);
        let chest = pumpkin_data::Block::CHEST.default_state.id.as_u16();
        level.set_block([1, 64, 2], chest, false);
        assert_eq!(level.block_entities().collect::<Vec<_>>(), vec![[1, 64, 2]]);
    }

    #[test]
    fn breaking_an_opaque_block_lights_the_hole() {
        let mut level = Level::default();
        level.insert(
            Chunk::new(0, 0, (0..24).map(|_| Section::empty()).collect())
                .with_light(crate::chunk::ChunkLight::filled_sky(15)),
        );
        assert_eq!(level.set_block([3, 70, 5], 1, false), Some(0));
        assert_eq!(level.light_at(3, 70, 5), (0, 0));
        assert_eq!(level.set_block([3, 70, 5], 0, false), Some(1));
        assert_eq!(level.light_at(3, 70, 5), (0, 15));
    }

    /// A light update lands in the sections that keep a layer (one with a
    /// block, and those beside it); an all-air column keeps none and reads
    /// open sky whatever the server sends.
    #[test]
    fn apply_light_patches_a_loaded_column() {
        let update = |sky: Option<u8>| {
            let (sky_mask, empty_sky_mask, layers) = match sky {
                Some(level) => (
                    vec![1 << 9],
                    vec![],
                    vec![crate::chunk::LightSection::from_bytes(
                        &[level << 4 | level; crate::chunk::LIGHT_NIBBLES],
                    )],
                ),
                None => (vec![], vec![1 << 9], vec![]),
            };
            crate::chunk::LightUpdate {
                sky_mask,
                empty_sky_mask,
                sky: layers,
                ..crate::chunk::LightUpdate::default()
            }
        };
        let mut level = Level::default();
        level.insert(Chunk::new(
            0,
            0,
            (0..24).map(|_| Section::empty()).collect(),
        ));
        assert!(level.apply_light(0, 0, &update(None)));
        assert_eq!(level.light_at(3, 70, 5), (0, 15), "no layer kept: open sky");

        let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
        sections[8].set(Section::index_of_block(0, 64, 0), 1);
        level.insert(Chunk::new(0, 0, sections));
        assert!(level.apply_light(0, 0, &update(None)));
        assert_eq!(level.light_at(3, 70, 5), (0, 0));
        assert!(level.apply_light(0, 0, &update(Some(15))));
        assert_eq!(level.light_at(3, 70, 5), (0, 15));
        assert!(!level.apply_light(1, 0, &crate::chunk::LightUpdate::default()));
    }

    #[test]
    fn a_nether_level_counts_blocks_from_zero() {
        let mut level = Level::default();
        level.set_dimension(&DimensionType::nether());
        assert_eq!(level.height(), (0, 16));
        level.insert(nether_chunk(0, 0));
        assert_eq!(level.chunk_count(), 1);
        assert_eq!(level.set_block([3, 0, 5], 1, false), Some(0));
        assert_eq!(level.set_block([3, 255, 5], 1, false), Some(0));
        assert_eq!(level.block_state(3, 255, 5), Some(1));
        assert_eq!(level.block_state(3, 256, 5), Some(0));
        assert_eq!(level.set_block([3, 256, 5], 1, false), None);
        assert_eq!(level.set_block([3, -1, 5], 1, false), None);
    }

    #[test]
    fn a_torch_in_the_nether_leaves_the_sky_dark() {
        let mut level = Level::default();
        level.set_dimension(&DimensionType::nether());
        level.insert(nether_chunk(0, 0));
        let torch = pumpkin_data::Block::TORCH.default_state.id.as_u16();
        level.set_block([8, 64, 8], torch, false);
        assert_eq!(level.light_at(8, 64, 8), (14, 0));
        level.set_block([8, 64, 8], 0, false);
        assert_eq!(level.light_at(8, 64, 8), (0, 0));
        assert!(!level.has_skylight());
    }

    #[test]
    fn an_edit_marks_the_sections_it_borders() {
        let count = |pos: [i32; 3]| {
            let mut out = SectionSet::default();
            sections_around(pos, Height::OVERWORLD.min_y, &mut out);
            out.len()
        };
        assert_eq!(count([5, 70, 5]), 1);
        assert_eq!(count([0, 70, 5]), 2);
        assert_eq!(count([15, 70, 0]), 4);
        assert_eq!(count([0, 64, 15]), 8);
        let mut out = SectionSet::default();
        sections_around(
            [5, Height::OVERWORLD.min_y + 16, 5],
            Height::OVERWORLD.min_y,
            &mut out,
        );
        assert!(out.contains(&(0, 0, 0)) && out.contains(&(0, 1, 0)));
    }
}
