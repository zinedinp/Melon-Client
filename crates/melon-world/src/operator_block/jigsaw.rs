//! The jigsaw block (`JigsawBlockEntity`).

use pumpkin_nbt::compound::NbtCompound;

use crate::particle::client::prop;

/// `JigsawBlockEntity.EMPTY_ID`, which is `Pools.EMPTY` too.
pub const EMPTY_ID: &str = "minecraft:empty";

/// `JigsawBlockEntity.JointType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joint {
    /// The piece attached may turn about the joint.
    Rollable,
    Aligned,
}

impl Joint {
    /// In vanilla's order, which the edit screen's button goes through.
    pub const ALL: [Self; 2] = [Self::Rollable, Self::Aligned];

    /// `getSerializedName`, as tag and packet carry it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Rollable => "rollable",
            Self::Aligned => "aligned",
        }
    }

    /// `StructureTemplate.getDefaultJointType` of the jigsaw block `state`.
    #[must_use]
    pub fn default_of(state: u16) -> Self {
        if is_vertical(state) {
            Self::Rollable
        } else {
            Self::Aligned
        }
    }
}

/// Whether the jigsaw block `state` faces up or down: only then has its joint
/// a choice.
#[must_use]
pub fn is_vertical(state: u16) -> bool {
    prop(state, "orientation").is_some_and(|orientation| {
        // Front, then top: `up_north`, but `north_up`.
        orientation.starts_with("up_") || orientation.starts_with("down_")
    })
}

/// What a jigsaw block holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JigsawBlock {
    pub name: String,
    pub target: String,
    pub pool: String,
    pub final_state: String,
    /// `None` when the tag names none: [`Joint::default_of`] the state.
    pub joint: Option<Joint>,
    pub selection_priority: i32,
    pub placement_priority: i32,
}

impl Default for JigsawBlock {
    fn default() -> Self {
        Self {
            name: EMPTY_ID.to_owned(),
            target: EMPTY_ID.to_owned(),
            pool: EMPTY_ID.to_owned(),
            final_state: "minecraft:air".to_owned(),
            joint: Some(Joint::Rollable),
            selection_priority: 0,
            placement_priority: 0,
        }
    }
}

impl JigsawBlock {
    /// `loadAdditional`.
    pub(super) fn from_nbt(tag: &NbtCompound) -> Self {
        let id = |key| {
            tag.get_string(key)
                .and_then(super::identifier)
                .unwrap_or_else(|| EMPTY_ID.to_owned())
        };
        Self {
            name: id("name"),
            target: id("target"),
            pool: id("pool"),
            final_state: tag
                .get_string("final_state")
                .unwrap_or("minecraft:air")
                .to_owned(),
            joint: match tag.get_string("joint") {
                Some("rollable") => Some(Joint::Rollable),
                Some("aligned") => Some(Joint::Aligned),
                _ => None,
            },
            selection_priority: tag.get_int("selection_priority").unwrap_or(0),
            placement_priority: tag.get_int("placement_priority").unwrap_or(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn a_joint_the_tag_leaves_out_follows_the_orientation() {
        let vertical: Vec<u16> = Block::JIGSAW
            .states
            .iter()
            .map(|state| state.id.as_u16())
            .filter(|&state| is_vertical(state))
            .collect();
        assert_eq!(vertical.len(), 8, "up and down, each with four tops");
        assert_eq!(Joint::default_of(vertical[0]), Joint::Rollable);
        let north_up = Block::JIGSAW.default_state.id.as_u16();
        assert_eq!(Joint::default_of(north_up), Joint::Aligned);

        let mut tag = NbtCompound::new();
        tag.put_string("name", "door".into());
        tag.put_string("pool", "Not An Id".into());
        tag.put_int("selection_priority", 7);
        let read = JigsawBlock::from_nbt(&tag);
        assert_eq!((read.joint, read.selection_priority), (None, 7));
        assert_eq!(read.name, "minecraft:door");
        assert_eq!(
            (read.pool.as_str(), read.target.as_str()),
            (EMPTY_ID, EMPTY_ID)
        );
        tag.put_string("joint", "aligned".into());
        assert_eq!(JigsawBlock::from_nbt(&tag).joint, Some(Joint::Aligned));
    }
}
