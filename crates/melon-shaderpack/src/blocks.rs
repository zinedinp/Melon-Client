//! `block.properties`, `entity.properties` and `item.properties`: which
//! id the shaders see for a block state (`mc_Entity.x`), an entity
//! (`entityId`) or an item (`heldItemId`).
//!
//! An entry is `[namespace:]name[:property=value[,value...]...]` or a
//! block tag `%[namespace:]tag`; entries are separated by spaces.

use pumpkin_data::tag::{RegistryKey, get_tag_values};
use pumpkin_data::{Block, BlockStateId};
use rustc_hash::FxHashMap;

use crate::properties::Properties;

/// The ids a pack gives.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ids {
    /// Block state id to the pack's id.
    pub blocks: FxHashMap<u16, i32>,
    /// Entity type name (`lightning_bolt`) to the pack's id.
    pub entities: FxHashMap<String, i32>,
    /// Item name to the pack's id.
    pub items: FxHashMap<String, i32>,
    /// `layer.<name>` moves: block state to its new layer
    /// (`solid`, `cutout`, `cutout_mipped`, `translucent`).
    pub layers: FxHashMap<u16, String>,
    /// What wasn't understood, for the log.
    pub unknown: Vec<String>,
    /// Which of `block.properties`, `entity.properties` and
    /// `item.properties` the pack has.
    #[serde(default)]
    pub files: [bool; 3],
}

/// `entityId` and `blockEntityId` of what the pack's file doesn't name.
pub(crate) const UNNAMED: i32 = 65535;

impl Ids {
    /// Reads the three files' entries; a block keeps the first id it gets.
    #[must_use]
    pub fn read(
        blocks: Option<&Properties>,
        entities: Option<&Properties>,
        items: Option<&Properties>,
    ) -> Self {
        let mut ids = Self {
            files: [blocks.is_some(), entities.is_some(), items.is_some()],
            ..Self::default()
        };
        if let Some(props) = blocks {
            for (key, value) in props.iter() {
                if let Some(id) = key.strip_prefix("block.") {
                    let Ok(mut id) = id.parse::<i32>() else {
                        ids.unknown.push(key.to_owned());
                        continue;
                    };
                    for entry in value.split_whitespace() {
                        // A second `block.<id> =` run into the line (some
                        // packs have them): its entries take that id.
                        if entry == "=" {
                            continue;
                        }
                        if let Some(next) = entry
                            .strip_prefix("block.")
                            .map(|rest| rest.trim_end_matches('='))
                            .and_then(|rest| rest.parse::<i32>().ok())
                        {
                            id = next;
                            continue;
                        }
                        let states = states_of(entry);
                        if states.is_empty() {
                            ids.unknown.push(entry.to_owned());
                        }
                        for state in states {
                            ids.blocks.entry(state).or_insert(id);
                        }
                    }
                } else if let Some(layer) = key.strip_prefix("layer.") {
                    for entry in value.split_whitespace() {
                        for state in states_of(entry) {
                            ids.layers.insert(state, layer.to_owned());
                        }
                    }
                }
            }
        }
        for (props, prefix, map) in [
            (entities, "entity.", &mut ids.entities),
            (items, "item.", &mut ids.items),
        ] {
            let Some(props) = props else {
                continue;
            };
            for (key, value) in props.with_prefix(prefix) {
                let Ok(id) = key.parse::<i32>() else {
                    continue;
                };
                for name in value.split_whitespace() {
                    let name = name.strip_prefix("minecraft:").unwrap_or(name);
                    map.entry(name.to_owned()).or_insert(id);
                }
            }
        }
        ids
    }

    /// `entityId` of entity type `name` (`minecraft:` optional): 0 without
    /// `entity.properties`, `UNNAMED` for one it doesn't name.
    #[must_use]
    pub fn entity(&self, name: &str) -> i32 {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        match self.entities.get(name) {
            Some(&id) => id,
            None if self.files[1] => UNNAMED,
            None => 0,
        }
    }

    /// `blockEntityId` of a block entity whose block has no id: 0 without
    /// `block.properties`, else `UNNAMED`.
    #[must_use]
    pub const fn unnamed_block_entity(&self) -> i32 {
        if self.files[0] { UNNAMED } else { 0 }
    }

    /// `blockEntityId` of a block entity on block state `state`.
    #[must_use]
    pub fn block_entity(&self, state: u16) -> i32 {
        self.blocks
            .get(&state)
            .copied()
            .unwrap_or_else(|| self.unnamed_block_entity())
    }

    /// `heldItemId` of item `name` (empty for none): 0 without
    /// `item.properties`, -1 for what it doesn't name (nothing among it).
    #[must_use]
    pub fn item(&self, name: &str) -> i32 {
        match self.items.get(name) {
            Some(&id) => id,
            None if self.files[2] => -1,
            None => 0,
        }
    }
}

/// The block ids as the meshes carry them: a byte per quad, each id the
/// pack gives a block numbered from 1 (0 is none).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DenseBlocks {
    /// By block state: its dense id.
    pub states: Vec<u8>,
    /// By dense id: the pack's id (`ids[0]` is -1, none).
    pub ids: Vec<i32>,
    /// The pack's ids past the most a byte numbers, left out.
    pub dropped: usize,
}

impl Ids {
    /// [`Self::blocks`] made dense, at most `most` ids, the smallest first.
    #[must_use]
    pub fn dense_blocks(&self, most: usize) -> DenseBlocks {
        let mut distinct: Vec<i32> = self.blocks.values().copied().collect();
        distinct.sort_unstable();
        distinct.dedup();
        let dropped = distinct.len().saturating_sub(most);
        distinct.truncate(most);
        let len = self
            .blocks
            .keys()
            .map(|&s| usize::from(s) + 1)
            .max()
            .unwrap_or(0);
        let mut states = vec![0u8; len];
        for (&state, id) in &self.blocks {
            if let Ok(at) = distinct.binary_search(id) {
                // At most `most` ids, which fits a byte.
                states[usize::from(state)] = u8::try_from(at + 1).unwrap_or(0);
            }
        }
        let mut ids = vec![-1];
        ids.extend(distinct);
        DenseBlocks {
            states,
            ids,
            dropped,
        }
    }
}

/// The block states an entry names.
pub(crate) fn states_of(entry: &str) -> Vec<u16> {
    if let Some(tag) = entry.strip_prefix('%') {
        let tag = if tag.contains(':') {
            tag.to_owned()
        } else {
            format!("minecraft:{tag}")
        };
        return get_tag_values(RegistryKey::Block, &tag)
            .unwrap_or_default()
            .iter()
            .flat_map(|name| states_of(name))
            .collect();
    }
    let parts: Vec<&str> = entry.split(':').collect();
    let (name, filters) = match parts.as_slice() {
        [ns, name, rest @ ..] if !name.contains('=') => {
            if *ns != "minecraft" {
                return Vec::new();
            }
            (*name, rest)
        }
        [name, rest @ ..] => (*name, rest),
        [] => return Vec::new(),
    };
    let Some(block) = Block::from_name(name) else {
        return Vec::new();
    };
    let filters: Vec<(&str, Vec<&str>)> = filters
        .iter()
        .filter_map(|f| f.split_once('='))
        .map(|(k, v)| (k, v.split(',').collect()))
        .collect();
    block
        .states
        .iter()
        .map(|s| s.id)
        .filter(|&id| matches(block, id, &filters))
        .map(BlockStateId::as_u16)
        .collect()
}

/// Whether state `id` has one of the listed values for each property.
fn matches(block: &Block, id: BlockStateId, filters: &[(&str, Vec<&str>)]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let Some(props) = block.properties(id) else {
        return false;
    };
    let props = props.to_props();
    filters.iter().all(|(key, values)| {
        props
            .iter()
            .any(|p| p.key_str() == *key && values.contains(&p.value_str()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glsl::preprocess::Defines;

    fn props(text: &str) -> Properties {
        let mut defines = Defines::default();
        defines.set("MC_VERSION", &crate::MC_VERSION.to_string());
        Properties::parse("shaders/block.properties", text, &defines).unwrap()
    }

    #[test]
    fn block_ids_become_dense_bytes_the_smallest_first() {
        let mut ids = Ids::default();
        ids.blocks.insert(3, 10008);
        ids.blocks.insert(7, 10008);
        ids.blocks.insert(5, 20000);
        ids.blocks.insert(9, 10010);
        let dense = ids.dense_blocks(2);
        assert_eq!(dense.ids, [-1, 10008, 10010]);
        assert_eq!(dense.states, [0, 0, 0, 1, 0, 0, 0, 1, 0, 2]);
        assert_eq!(dense.dropped, 1, "20000 is past the two");
        assert_eq!(
            Ids::default().dense_blocks(239),
            DenseBlocks {
                ids: vec![-1],
                ..DenseBlocks::default()
            }
        );
    }

    #[test]
    fn names_properties_and_tags_become_states() {
        let blocks = props(
            "\
#if MC_VERSION >= 12006
block.10008=oak_leaves minecraft:wheat:age=7 %minecraft:flowers short_grass
block.10010=oak_leaves copper_golem block.10011 = birch_leaves
#else
block.10008=tallgrass
#endif
layer.translucent=glass
",
        );
        let entities = props("entity.11000=minecraft:lightning_bolt\n");
        let ids = Ids::read(Some(&blocks), Some(&entities), None);
        let leaves = Block::OAK_LEAVES.default_state.id.as_u16();
        assert_eq!(ids.blocks.get(&leaves), Some(&10008), "the first id stays");
        let wheat: Vec<_> = Block::WHEAT.states.iter().map(|s| s.id.as_u16()).collect();
        assert_eq!(
            wheat.iter().filter(|s| ids.blocks.contains_key(s)).count(),
            1
        );
        let birch = Block::BIRCH_LEAVES.default_state.id.as_u16();
        assert_eq!(ids.blocks.get(&birch), Some(&10011));
        let dandelion = Block::DANDELION.default_state.id.as_u16();
        assert_eq!(ids.blocks.get(&dandelion), Some(&10008));
        assert!(
            ids.unknown.contains(&"copper_golem".to_owned())
                || Block::from_name("copper_golem").is_some()
        );
        assert_eq!(ids.entities.get("lightning_bolt"), Some(&11000));
        assert_eq!(ids.entity("minecraft:lightning_bolt"), 11000);
        assert_eq!(ids.entity("zombie"), UNNAMED, "the file names it not");
        assert_eq!(ids.unnamed_block_entity(), UNNAMED);
        assert_eq!(ids.block_entity(birch), 10011, "a block's id names it");
        let stone = Block::STONE.default_state.id.as_u16();
        assert_eq!(ids.block_entity(stone), UNNAMED);
        assert_eq!(ids.item("stone"), 0, "no item.properties");
        assert_eq!(Ids::default().entity("zombie"), 0, "no entity.properties");
        let items = Ids::read(None, None, Some(&props("item.5=stone\n")));
        assert_eq!((items.item("stone"), items.item("")), (5, -1));
        assert_eq!(items.unnamed_block_entity(), 0);
        let glass = Block::GLASS.default_state.id.as_u16();
        assert_eq!(
            ids.layers.get(&glass).map(String::as_str),
            Some("translucent")
        );
    }
}
