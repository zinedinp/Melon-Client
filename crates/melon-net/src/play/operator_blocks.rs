//! What the edit screens of a structure block and a jigsaw block tell the server.

use std::io::Write;

use anyhow::Result;
use melon_protocol::packet;
use melon_protocol::varint::{write_var_int, write_var_long};
use melon_world::operator_block::jigsaw::{JigsawBlock, Joint};
use melon_world::operator_block::structure::{StructureBlock, StructureUpdate};
use miraculix::cast::Cast;
use pumpkin_data::block_rotation::{Mirror, Rotation};

use super::{Session, game};

/// `ServerboundSetStructureBlockPacket`'s flags.
const FLAG_IGNORE_ENTITIES: u8 = 1;
const FLAG_SHOW_AIR: u8 = 2;
const FLAG_SHOW_BOUNDING_BOX: u8 = 4;
const FLAG_STRICT: u8 = 8;

impl Session {
    /// `ServerboundSetStructureBlockPacket`: the structure block at `pos` as
    /// edited, and what to do with it.
    pub fn send_set_structure_block(
        &self,
        pos: [i32; 3],
        update: StructureUpdate,
        block: &StructureBlock,
    ) {
        self.send(game::id::SB_SET_STRUCTURE_BLOCK, |buf| {
            write_set_structure_block(buf, pos, update, block)
        });
    }

    /// `ServerboundSetJigsawBlockPacket`: the jigsaw block at `pos` as edited.
    pub fn send_set_jigsaw_block(&self, pos: [i32; 3], block: &JigsawBlock) {
        self.send(game::id::SB_SET_JIGSAW_BLOCK, |buf| {
            write_set_jigsaw_block(buf, pos, block)
        });
    }

    /// `ServerboundJigsawGeneratePacket`: builds from the jigsaw block at `pos`,
    /// `levels` pieces deep.
    pub fn send_jigsaw_generate(&self, pos: [i32; 3], levels: i32, keep_jigsaws: bool) {
        self.send(game::id::SB_JIGSAW_GENERATE, |buf| {
            buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
            write_var_int(buf, levels)?;
            packet::write_bool(buf, keep_jigsaws)
        });
    }
}

fn write_set_structure_block(
    buf: &mut Vec<u8>,
    pos: [i32; 3],
    update: StructureUpdate,
    block: &StructureBlock,
) -> Result<()> {
    buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
    write_var_int(buf, update.id())?;
    write_var_int(buf, block.mode.id())?;
    packet::write_string(buf, &block.name)?;
    // A byte each. Vanilla cuts the higher bits off, which turns 200 into -56;
    // here it stays the most the server takes.
    for value in block.offset.iter().chain(&block.size) {
        buf.write_all(&value.saturating_as::<i8>().to_be_bytes())?;
    }
    write_var_int(
        buf,
        match block.mirror {
            Mirror::None => 0,
            Mirror::LeftRight => 1,
            Mirror::FrontBack => 2,
        },
    )?;
    write_var_int(
        buf,
        match block.rotation {
            Rotation::None => 0,
            Rotation::Clockwise90 => 1,
            Rotation::Rotate180 => 2,
            Rotation::CounterClockwise90 => 3,
        },
    )?;
    packet::write_string(buf, &block.data)?;
    packet::write_f32_be(buf, block.integrity)?;
    write_var_long(buf, block.seed)?;
    let flags = [
        (block.ignore_entities, FLAG_IGNORE_ENTITIES),
        (block.show_air, FLAG_SHOW_AIR),
        (block.show_bounding_box, FLAG_SHOW_BOUNDING_BOX),
        (block.strict, FLAG_STRICT),
    ]
    .into_iter()
    .filter(|&(on, _)| on)
    .fold(0, |flags, (_, flag)| flags | flag);
    Ok(buf.write_all(&[flags])?)
}

fn write_set_jigsaw_block(buf: &mut Vec<u8>, pos: [i32; 3], block: &JigsawBlock) -> Result<()> {
    buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
    let joint = block.joint.unwrap_or(Joint::Aligned).name();
    for text in [
        &block.name,
        &block.target,
        &block.pool,
        &block.final_state,
        joint,
    ] {
        packet::write_string(buf, text)?;
    }
    write_var_int(buf, block.selection_priority)?;
    Ok(write_var_int(buf, block.placement_priority)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;
    use pumpkin_data::packet::CURRENT_MC_VERSION;
    use pumpkin_protocol::ServerPacket;
    use pumpkin_protocol::java::server::play::{SSetJigsawBlock, SSetStructureBlock};

    #[test]
    fn a_structure_block_arrives_as_it_was_edited() {
        let block = StructureBlock {
            name: "melon:hut".into(),
            offset: [-3, 200, 4],
            size: [5, 6, 7],
            mirror: Mirror::FrontBack,
            rotation: Rotation::CounterClockwise90,
            data: "chest".into(),
            strict: true,
            show_bounding_box: false,
            integrity: 0.5,
            seed: -9,
            ..StructureBlock::placed(Block::STRUCTURE_BLOCK.default_state.id.as_u16())
        };
        let mut buf = Vec::new();
        write_set_structure_block(&mut buf, [1, 64, -2], StructureUpdate::Scan, &block).unwrap();
        let mut body = buf.as_slice();
        let read = SSetStructureBlock::read(&mut body, &CURRENT_MC_VERSION).unwrap();
        assert_eq!(body, [0; 0]);
        assert_eq!((read.action.0, read.mode.0), (3, 1));
        assert_eq!((read.name, read.metadata), ("melon:hut", "chest"));
        assert_eq!((read.offset_x, read.offset_y, read.offset_z), (-3, 48, 4));
        assert_eq!((read.size_x, read.size_y, read.size_z), (5, 6, 7));
        assert_eq!((read.mirror.0, read.rotation.0, read.seed.0), (2, 3, -9));
        assert_eq!(read.flags, FLAG_IGNORE_ENTITIES | FLAG_STRICT);
        assert!((read.integrity - 0.5).abs() < f32::EPSILON);
    }

    #[test]
    fn a_jigsaw_block_arrives_as_it_was_edited() {
        let block = JigsawBlock {
            name: "melon:door".into(),
            target: "melon:frame".into(),
            pool: "melon:rooms".into(),
            final_state: "minecraft:stone".into(),
            joint: Some(Joint::Rollable),
            selection_priority: 300,
            placement_priority: -1,
        };
        let mut buf = Vec::new();
        write_set_jigsaw_block(&mut buf, [1, 64, -2], &block).unwrap();
        let mut body = buf.as_slice();
        let read = SSetJigsawBlock::read(&mut body, &CURRENT_MC_VERSION).unwrap();
        assert_eq!(body, [0; 0]);
        assert_eq!(
            [
                read.name,
                read.target,
                read.pool,
                read.final_state,
                read.joint
            ],
            [
                "melon:door",
                "melon:frame",
                "melon:rooms",
                "minecraft:stone",
                "rollable"
            ]
        );
        assert_eq!(
            (read.selection_priority.0, read.placement_priority.0),
            (300, -1)
        );
    }
}
