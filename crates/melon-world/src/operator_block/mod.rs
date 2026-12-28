//! The structure block and the jigsaw block as the client knows them: what their
//! edit screens show. Unlike a command block's, their tags come with the chunk
//! and with every change, so the level keeps them.

pub mod jigsaw;
pub mod structure;

use pumpkin_data::{Block, BlockStateId};
use pumpkin_nbt::tag::NbtTag;

use jigsaw::JigsawBlock;
use structure::StructureBlock;

/// Which of the two a block is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Structure,
    Jigsaw,
}

impl Kind {
    /// The kind of the block `state`, if it is one.
    #[must_use]
    pub fn of(state: u16) -> Option<Self> {
        let block = BlockStateId::new(state)?.to_block_id();
        if block == Block::STRUCTURE_BLOCK.id {
            Some(Self::Structure)
        } else if block == Block::JIGSAW.id {
            Some(Self::Jigsaw)
        } else {
            None
        }
    }

    /// The kind of the block entity type `id`, as packets name it.
    #[must_use]
    pub fn of_block_entity(id: i32) -> Option<Self> {
        if id == i32::from(Block::STRUCTURE_BLOCK.block_entity_type) {
            Some(Self::Structure)
        } else if id == i32::from(Block::JIGSAW.block_entity_type) {
            Some(Self::Jigsaw)
        } else {
            None
        }
    }
}

/// What such a block holds.
#[derive(Clone, Debug, PartialEq)]
pub enum OperatorBlock {
    Structure(StructureBlock),
    Jigsaw(JigsawBlock),
}

impl OperatorBlock {
    /// The block entity's `loadAdditional`; `None` when `tag` is no compound.
    #[must_use]
    pub fn from_nbt(kind: Kind, tag: &NbtTag) -> Option<Self> {
        let NbtTag::Compound(tag) = tag else {
            return None;
        };
        Some(match kind {
            Kind::Structure => Self::Structure(StructureBlock::from_nbt(tag)),
            Kind::Jigsaw => Self::Jigsaw(JigsawBlock::from_nbt(tag)),
        })
    }

    /// What the block `state` holds just placed; `None` when it is neither.
    #[must_use]
    pub fn placed(state: u16) -> Option<Self> {
        Some(match Kind::of(state)? {
            Kind::Structure => Self::Structure(StructureBlock::placed(state)),
            Kind::Jigsaw => Self::Jigsaw(JigsawBlock::default()),
        })
    }

    #[must_use]
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Structure(_) => Kind::Structure,
            Self::Jigsaw(_) => Kind::Jigsaw,
        }
    }
}

/// `Identifier.tryParse(..).toString()`: `text` with its namespace, `None` when
/// it is no identifier.
#[must_use]
pub fn identifier(text: &str) -> Option<String> {
    let (namespace, path) = match text.split_once(':') {
        Some(("", path)) => ("minecraft", path),
        Some((namespace, path)) => (namespace, path),
        None => ("minecraft", text),
    };
    let plain = |c: char| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.');
    let valid = namespace != ".."
        && namespace.chars().all(plain)
        && path.chars().all(|c| plain(c) || c == '/');
    valid.then(|| format!("{namespace}:{path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_get_their_namespace_or_are_none() {
        assert_eq!(identifier("empty").as_deref(), Some("minecraft:empty"));
        assert_eq!(identifier(":a/b").as_deref(), Some("minecraft:a/b"));
        assert_eq!(identifier("lobby:x.y").as_deref(), Some("lobby:x.y"));
        assert_eq!(identifier("").as_deref(), Some("minecraft:"));
        for bad in ["Not Valid", "a/b:c", "a:b:c", "..:x"] {
            assert_eq!(identifier(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_placed_block_holds_what_vanilla_starts_it_with() {
        let state = |block: &Block| block.default_state.id.as_u16();
        let Some(OperatorBlock::Structure(structure)) =
            OperatorBlock::placed(state(&Block::STRUCTURE_BLOCK))
        else {
            panic!("a structure block");
        };
        assert_eq!(structure.mode, structure::StructureMode::Load);
        assert_eq!((structure.offset, structure.size), ([0, 1, 0], [0; 3]));
        assert!(structure.ignore_entities && structure.show_bounding_box);
        assert_eq!(
            OperatorBlock::placed(state(&Block::JIGSAW)).map(|block| block.kind()),
            Some(Kind::Jigsaw)
        );
        assert_eq!(OperatorBlock::placed(state(&Block::STONE)), None);
    }
}
