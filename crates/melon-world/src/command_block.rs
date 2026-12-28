//! Command blocks and minecarts with one, as far as the client knows them
//! (`BaseCommandBlock`, `CommandBlockEntity`): what their edit screen shows.

use melon_protocol::component::{Component, decode};
use pumpkin_data::{Block, BlockStateId};
use pumpkin_nbt::tag::NbtTag;
use pumpkin_protocol::ser::nbt_tag_to_json_ext;

use crate::particle::client::prop;

/// `CommandBlockEntity.Mode`: which of the three blocks it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The chain command block.
    Sequence,
    /// The repeating command block.
    Auto,
    /// The impulse command block.
    Redstone,
}

impl Mode {
    /// In vanilla's order, which the edit screen's button goes through.
    pub const ALL: [Self; 3] = [Self::Sequence, Self::Auto, Self::Redstone];

    /// `CommandBlockEntity.getMode`; `None` when `state` is no command block.
    #[must_use]
    pub fn of(state: u16) -> Option<Self> {
        let block = BlockStateId::new(state)?.to_block_id();
        if block == Block::CHAIN_COMMAND_BLOCK.id {
            Some(Self::Sequence)
        } else if block == Block::REPEATING_COMMAND_BLOCK.id {
            Some(Self::Auto)
        } else if block == Block::COMMAND_BLOCK.id {
            Some(Self::Redstone)
        } else {
            None
        }
    }

    /// The enum's ordinal, as `ServerboundSetCommandBlockPacket` carries it.
    #[must_use]
    pub const fn id(self) -> i32 {
        match self {
            Self::Sequence => 0,
            Self::Auto => 1,
            Self::Redstone => 2,
        }
    }
}

/// What a command block has beyond a minecart's: how and when it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    pub mode: Mode,
    /// Runs only when the block behind it succeeded.
    pub conditional: bool,
    /// Runs without redstone (`CommandBlockEntity.isAutomatic`).
    pub automatic: bool,
}

impl Options {
    /// The options of the command block `state`, `automatic` from its block
    /// entity; `None` when `state` is no command block.
    #[must_use]
    pub fn of(state: u16, automatic: bool) -> Option<Self> {
        Some(Self {
            mode: Mode::of(state)?,
            conditional: prop(state, "conditional").as_deref() == Some("true"),
            automatic,
        })
    }
}

/// `BaseCommandBlock`: what a command block and a minecart with one share.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandBlock {
    pub command: String,
    /// `isTrackOutput`: keeps the last output.
    pub track_output: bool,
    /// `getLastOutput`, `None` for none.
    pub last_output: Option<Component>,
}

impl Default for CommandBlock {
    fn default() -> Self {
        Self {
            command: String::new(),
            track_output: true,
            last_output: None,
        }
    }
}

/// A command block's block entity, as the server sends it when a player opens it.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandBlockTag {
    pub block: CommandBlock,
    pub automatic: bool,
}

impl CommandBlockTag {
    /// `CommandBlockEntity.loadAdditional`.
    #[must_use]
    pub fn from_nbt(tag: &NbtTag) -> Option<Self> {
        let NbtTag::Compound(tag) = tag else {
            return None;
        };
        let track_output = tag.get_bool("TrackOutput").unwrap_or(true);
        Some(Self {
            block: CommandBlock {
                command: tag.get_string("Command").unwrap_or_default().to_owned(),
                track_output,
                last_output: tag
                    .get("LastOutput")
                    .filter(|_| track_output)
                    .map(|output| decode::component(&nbt_tag_to_json_ext(output, true))),
            },
            automatic: tag.get_bool("auto").unwrap_or(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_nbt::compound::NbtCompound;

    #[test]
    fn the_state_says_the_mode_and_whether_it_is_conditional() {
        let of = |block: &Block| Options::of(block.default_state.id.as_u16(), true);
        let modes = [
            &Block::CHAIN_COMMAND_BLOCK,
            &Block::REPEATING_COMMAND_BLOCK,
            &Block::COMMAND_BLOCK,
        ]
        .map(|block| of(block).map(|options| options.mode));
        assert_eq!(modes, Mode::ALL.map(Some));
        assert_eq!(of(&Block::STONE), None);
        let conditional: Vec<bool> = Block::COMMAND_BLOCK
            .states
            .iter()
            .filter_map(|state| Options::of(state.id.as_u16(), false))
            .map(|options| options.conditional)
            .collect();
        assert_eq!(conditional.iter().filter(|&&on| on).count(), 6);
        assert_eq!(conditional.len(), 12);
    }

    #[test]
    fn the_output_counts_only_while_it_is_tracked() {
        let mut tag = NbtCompound::new();
        tag.put_string("Command", "say hi".into());
        tag.put_string("LastOutput", "[12:00:00] hi".into());
        tag.put_bool("auto", true);
        let read = |tag: &NbtCompound| {
            CommandBlockTag::from_nbt(&NbtTag::Compound(tag.clone())).expect("a compound")
        };
        let tracked = read(&tag);
        assert_eq!(tracked.block.command, "say hi");
        assert!(tracked.automatic && tracked.block.track_output);
        let output = tracked.block.last_output.expect("an output");
        assert_eq!(output.plain_text(), "[12:00:00] hi");
        tag.put_bool("TrackOutput", false);
        assert_eq!(read(&tag).block.last_output, None);
    }

    #[test]
    fn a_minecart_takes_its_command_from_the_entity_data() {
        use crate::entity::tracker::Entities;
        use crate::entity::wire::{AddEntity, DataValue, EntityPacket};
        use pumpkin_data::entity::EntityType;
        use pumpkin_data::tracked_data::command_block_minecart as data;

        let mut entities = Entities::default();
        for (id, ty) in [
            (5, &EntityType::COMMAND_BLOCK_MINECART),
            (6, &EntityType::MINECART),
        ] {
            let add = AddEntity {
                id,
                uuid: uuid::Uuid::nil(),
                kind: i32::from(ty.id),
                pos: [0.0; 3],
                velocity: [0.0; 3],
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                data: 0,
            };
            entities.apply(EntityPacket::Add(add), 1);
        }
        let values = vec![
            (
                data::DATA_ID_COMMAND_NAME.id.0,
                DataValue::String("say hi".into()),
            ),
            (
                data::DATA_ID_LAST_OUTPUT.id.0,
                DataValue::Text(Box::new(Component::text("hi"))),
            ),
        ];
        entities.apply(EntityPacket::Data { id: 5, values }, 1);
        let block = |entities: &Entities, id| entities.get(id).unwrap().command_block.clone();
        assert_eq!(block(&entities, 6), None);
        let cart = block(&entities, 5).expect("a command");
        assert_eq!(cart.command, "say hi");
        assert_eq!(cart.last_output, Some(Component::text("hi")));
        entities.set_track_output(5, false);
        let cart = block(&entities, 5).expect("a command");
        assert_eq!((cart.track_output, cart.last_output), (false, None));
    }

    #[test]
    fn an_empty_tag_is_a_new_command_block() {
        let tag = CommandBlockTag::from_nbt(&NbtTag::Compound(NbtCompound::new()));
        assert_eq!(
            tag,
            Some(CommandBlockTag {
                block: CommandBlock::default(),
                automatic: false,
            })
        );
        assert_eq!(CommandBlockTag::from_nbt(&NbtTag::Int(1)), None);
    }
}
