//! The structure block (`StructureBlockEntity`).

use pumpkin_data::block_rotation::{Mirror, Rotation};
use pumpkin_nbt::compound::NbtCompound;

use crate::particle::client::prop;

/// `MAX_OFFSET_PER_AXIS` and `MAX_SIZE_PER_AXIS`.
const MAX_PER_AXIS: i32 = 48;

/// `StructureMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructureMode {
    Save,
    Load,
    Corner,
    Data,
}

impl StructureMode {
    /// In vanilla's order. The edit screen offers Data only with Alt held.
    pub const ALL: [Self; 4] = [Self::Save, Self::Load, Self::Corner, Self::Data];

    /// The enum's ordinal, as the packet carries it.
    #[must_use]
    pub const fn id(self) -> i32 {
        match self {
            Self::Save => 0,
            Self::Load => 1,
            Self::Corner => 2,
            Self::Data => 3,
        }
    }

    /// `StructureBlock.MODE` of the block `state`, else Data.
    fn of_state(state: u16) -> Self {
        match prop(state, "mode").as_deref() {
            Some("save") => Self::Save,
            Some("load") => Self::Load,
            Some("corner") => Self::Corner,
            _ => Self::Data,
        }
    }

    /// `LEGACY_CODEC`, else Data.
    fn of_tag(name: Option<&str>) -> Self {
        match name {
            Some("SAVE") => Self::Save,
            Some("LOAD") => Self::Load,
            Some("CORNER") => Self::Corner,
            _ => Self::Data,
        }
    }
}

/// `StructureBlockEntity.UpdateType`: what the server does besides taking the values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructureUpdate {
    /// Nothing.
    Data,
    Save,
    Load,
    /// Finds the size from the corner blocks.
    Scan,
}

impl StructureUpdate {
    /// The enum's ordinal, as the packet carries it.
    #[must_use]
    pub const fn id(self) -> i32 {
        match self {
            Self::Data => 0,
            Self::Save => 1,
            Self::Load => 2,
            Self::Scan => 3,
        }
    }
}

/// What a structure block holds.
#[expect(
    clippy::struct_excessive_bools,
    reason = "vanilla's four independent switches"
)]
#[derive(Clone, Debug, PartialEq)]
pub struct StructureBlock {
    pub mode: StructureMode,
    /// The structure's identifier, empty for none.
    pub name: String,
    /// `getStructurePos`: from the block to the structure's corner.
    pub offset: [i32; 3],
    pub size: [i32; 3],
    pub mirror: Mirror,
    pub rotation: Rotation,
    /// `getMetaData`: the Data mode's tag.
    pub data: String,
    pub ignore_entities: bool,
    pub strict: bool,
    pub show_air: bool,
    pub show_bounding_box: bool,
    pub integrity: f32,
    pub seed: i64,
}

impl StructureBlock {
    /// The block entity of a block just placed with `state`.
    #[must_use]
    pub fn placed(state: u16) -> Self {
        Self {
            mode: StructureMode::of_state(state),
            name: String::new(),
            offset: [0, 1, 0],
            size: [0; 3],
            mirror: Mirror::None,
            rotation: Rotation::None,
            data: String::new(),
            ignore_entities: true,
            strict: false,
            show_air: false,
            show_bounding_box: true,
            integrity: 1.0,
            seed: 0,
        }
    }

    /// `loadAdditional`.
    pub(super) fn from_nbt(tag: &NbtCompound) -> Self {
        let text = |key| tag.get_string(key).unwrap_or_default().to_owned();
        let flag = |key, otherwise| tag.get_bool(key).unwrap_or(otherwise);
        let int = |key, otherwise, min| {
            let value = tag.get_int(key).unwrap_or(otherwise);
            value.clamp(min, MAX_PER_AXIS)
        };
        Self {
            mode: StructureMode::of_tag(tag.get_string("mode")),
            name: text("name"),
            offset: [("posX", 0), ("posY", 1), ("posZ", 0)]
                .map(|(key, otherwise)| int(key, otherwise, -MAX_PER_AXIS)),
            size: ["sizeX", "sizeY", "sizeZ"].map(|key| int(key, 0, 0)),
            mirror: match tag.get_string("mirror") {
                Some("LEFT_RIGHT") => Mirror::LeftRight,
                Some("FRONT_BACK") => Mirror::FrontBack,
                _ => Mirror::None,
            },
            rotation: match tag.get_string("rotation") {
                Some("CLOCKWISE_90") => Rotation::Clockwise90,
                Some("CLOCKWISE_180") => Rotation::Rotate180,
                Some("COUNTERCLOCKWISE_90") => Rotation::CounterClockwise90,
                _ => Rotation::None,
            },
            data: text("metadata"),
            ignore_entities: flag("ignoreEntities", true),
            strict: flag("strict", false),
            show_air: flag("showair", false),
            show_bounding_box: flag("showboundingbox", true),
            integrity: tag.get_float("integrity").unwrap_or(1.0),
            seed: tag.get_long("seed").unwrap_or(0),
        }
    }

    /// `renderMode` and `getRenderableBox`: the lowest and highest corner of the
    /// box to outline, from the block's own; `None` when none shows.
    #[must_use]
    pub fn shown_box(&self) -> Option<[[i32; 3]; 2]> {
        let shows = match self.mode {
            StructureMode::Save => true,
            StructureMode::Load => self.show_bounding_box,
            StructureMode::Corner | StructureMode::Data => false,
        };
        if !shows || self.size.iter().any(|&edge| edge < 1) {
            return None;
        }
        let [width, height, depth] = self.size;
        // The structure's first and last column, turned about the first as its
        // blocks are when it is placed.
        let turn = |x: i32, z: i32| {
            let (x, z) = match self.mirror {
                Mirror::None => (x, z),
                Mirror::LeftRight => (x, -z),
                Mirror::FrontBack => (-x, z),
            };
            match self.rotation {
                Rotation::None => (x, z),
                Rotation::Clockwise90 => (-z, x),
                Rotation::Rotate180 => (-x, -z),
                Rotation::CounterClockwise90 => (z, -x),
            }
        };
        let (x, z) = turn(width - 1, depth - 1);
        let [ox, oy, oz] = self.offset;
        Some([
            [ox + x.min(0), oy, oz + z.min(0)],
            [ox + x.max(0) + 1, oy + height, oz + z.max(0) + 1],
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    fn block() -> StructureBlock {
        StructureBlock {
            mode: StructureMode::Load,
            size: [3, 4, 5],
            ..StructureBlock::placed(Block::STRUCTURE_BLOCK.default_state.id.as_u16())
        }
    }

    #[test]
    fn a_tag_is_read_with_vanillas_limits_and_defaults() {
        let mut tag = NbtCompound::new();
        tag.put_string("name", "melon:hut".into());
        tag.put_string("mode", "SAVE".into());
        tag.put_string("rotation", "CLOCKWISE_180".into());
        tag.put_string("mirror", "FRONT_BACK".into());
        tag.put_int("posX", -99);
        tag.put_int("sizeZ", 99);
        tag.put_int("sizeX", -1);
        tag.put_bool("ignoreEntities", false);
        let read = StructureBlock::from_nbt(&tag);
        assert_eq!(
            (read.name.as_str(), read.mode),
            ("melon:hut", StructureMode::Save)
        );
        assert_eq!((read.offset, read.size), ([-48, 1, 0], [0, 0, 48]));
        assert_eq!(read.rotation, Rotation::Rotate180);
        assert_eq!(read.mirror, Mirror::FrontBack);
        assert!(!read.ignore_entities && read.show_bounding_box);
        assert!((read.integrity - 1.0).abs() < f32::EPSILON);
        let empty = StructureBlock::from_nbt(&NbtCompound::new());
        assert_eq!(empty.mode, StructureMode::Data);
    }

    /// `getRenderableBox`'s corners for a 3x4x5 structure one block up.
    #[test]
    fn the_box_turns_and_mirrors_about_the_structures_corner() {
        let shown = |mirror, rotation| {
            let block = StructureBlock {
                mirror,
                rotation,
                ..block()
            };
            block.shown_box().expect("a box")
        };
        let plain = shown(Mirror::None, Rotation::None);
        assert_eq!(plain, [[0, 1, 0], [3, 5, 5]]);
        let turned = shown(Mirror::None, Rotation::Clockwise90);
        assert_eq!(turned, [[-4, 1, 0], [1, 5, 3]]);
        let half = shown(Mirror::None, Rotation::Rotate180);
        assert_eq!(half, [[-2, 1, -4], [1, 5, 1]]);
        let back = shown(Mirror::None, Rotation::CounterClockwise90);
        assert_eq!(back, [[0, 1, -2], [5, 5, 1]]);
        let mirrored = shown(Mirror::LeftRight, Rotation::None);
        assert_eq!(mirrored, [[0, 1, -4], [3, 5, 1]]);
        let both = shown(Mirror::FrontBack, Rotation::Clockwise90);
        assert_eq!(both, [[-4, 1, -2], [1, 5, 1]]);
    }

    #[test]
    fn only_save_and_load_show_a_box() {
        let with = |mode, show_bounding_box, size| {
            let block = StructureBlock {
                mode,
                size,
                show_bounding_box,
                ..block()
            };
            block.shown_box().is_some()
        };
        let size = [1, 1, 1];
        assert!(with(StructureMode::Save, false, size), "Save has no switch");
        assert!(with(StructureMode::Load, true, size));
        assert!(!with(StructureMode::Load, false, size));
        assert!(!with(StructureMode::Corner, true, size));
        assert!(!with(StructureMode::Data, true, size));
        assert!(!with(StructureMode::Save, true, [1, 0, 1]));
    }
}
