//! `MultiPlayerGameMode.performUseItemOn` as the client sees it: who takes
//! a right click on a block. First the block with the held item
//! (`useItemOn`), then, for the main hand, the block alone
//! (`useWithoutItem`), and only then the item (`Item.useOn`: placing a
//! block, stripping a log...).
//!
//! The client has to agree with the server here: a block that takes the
//! click on the server but not in this prediction leaves a ghost block of
//! the held item behind, and an item use the client misses loses its swing.

mod block;
mod item;
#[cfg(test)]
mod tests;

pub use block::{use_item_on, use_without_item};
pub use item::{use_on, use_on_sound};

use glam::DVec3;
use melon_core::bits::Bits;
use miraculix::cast::Cast;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::{Block, BlockStateId};

use crate::block_placement::Dir;

/// `InteractionResult`, as far as the client tells them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// `PASS`: the next step tries.
    Pass,
    /// `TRY_WITH_EMPTY_HAND`: `useWithoutItem` next, for the main hand.
    TryEmptyHand,
    /// The click is over. `SUCCESS` swings the hand; `CONSUME` and
    /// `SUCCESS_SERVER` (the server swings) don't.
    Taken { swing: bool },
    /// `FAIL`: over without a swing, and the other hand doesn't try.
    Fail,
}

impl Reply {
    pub const SUCCESS: Reply = Reply::Taken { swing: true };
    pub const CONSUME: Reply = Reply::Taken { swing: false };

    /// `SUCCESS` when `taken`, else `otherwise`.
    fn success_or(taken: bool, otherwise: Reply) -> Reply {
        if taken { Reply::SUCCESS } else { otherwise }
    }
}

melon_core::bits! {
    /// What the clicking player may do.
    pub enum Ability {
        /// `Abilities.mayBuild`: not in adventure or spectator mode.
        MayBuild,
        /// `Player.canEat(false)`: hungry, or invulnerable.
        CanEat,
        /// `canUseGameMasterBlocks`: creative with permission level 2.
        GameMaster,
        /// Gliding with an elytra (a firework then boosts, not launches).
        FallFlying,
    }
}

/// The clicking player's [`Ability`]s.
pub type Player = Bits<Ability>;

/// One right click on a block, with one hand.
#[derive(Clone, Copy)]
pub struct Click<'a> {
    /// The block clicked.
    pub state: u16,
    /// The face clicked.
    pub face: Dir,
    /// Where the ray hit, from the block's lowest corner.
    pub at: DVec3,
    /// Whether the block above is air (a hoe tills and a shovel flattens only then).
    pub above_air: bool,
    /// The clicking hand is the main hand.
    pub main_hand: bool,
    /// The main hand's stack, then the off hand's.
    pub hands: [&'a ItemStack; 2],
    /// The block is a waxed sign.
    pub waxed: bool,
    pub player: Player,
}

impl<'a> Click<'a> {
    /// The clicking hand's stack.
    #[must_use]
    pub fn held(&self) -> &'a ItemStack {
        self.hands[usize::from(!self.main_hand)]
    }

    /// The other hand's stack.
    fn other(&self) -> &'a ItemStack {
        self.hands[usize::from(self.main_hand)]
    }

    fn block(&self) -> &'static Block {
        BlockStateId::new(self.state).map_or(&Block::AIR, Block::from_state_id)
    }

    /// The clicked state's value of property `key`.
    fn prop(&self, key: &str) -> Option<&'static str> {
        let id = BlockStateId::new(self.state)?;
        Block::from_state_id(id)
            .properties(id)?
            .to_props()
            .into_iter()
            .find(|p| p.key_str() == key)
            .map(pumpkin_data::Property::value_str)
    }

    /// A boolean property, `false` when the state has none.
    fn flag(&self, key: &str) -> bool {
        self.prop(key) == Some("true")
    }

    /// A number property.
    fn number(&self, key: &str) -> Option<u8> {
        self.prop(key)?.parse().ok()
    }

    /// The block's `facing`.
    fn facing(&self) -> Option<Dir> {
        Some(match self.prop("facing")? {
            "down" => Dir::Down,
            "up" => Dir::Up,
            "north" => Dir::North,
            "south" => Dir::South,
            "west" => Dir::West,
            "east" => Dir::East,
            _ => return None,
        })
    }

    /// `SelectableSlotContainer.getHitSlot`: the slot of a `rows` by
    /// `columns` front (a shelf, a chiseled bookshelf) the click points at,
    /// `None` off its front.
    fn hit_slot(&self, rows: u8, columns: u8) -> Option<u8> {
        let facing = self.facing()?;
        if facing != self.face {
            return None;
        }
        let (x, y, z) = (self.at.x, self.at.y, self.at.z);
        let across = match facing {
            Dir::North => 1.0 - x,
            Dir::South => x,
            Dir::West => z,
            Dir::East => 1.0 - z,
            Dir::Up | Dir::Down => return None,
        };
        let section = |v: f64, count: u8| {
            let size = 16.0 / f64::from(count);
            let index = (v * 16.0 / size).floor().saturating_as::<i32>();
            u8::try_from(index.clamp(0, i32::from(count) - 1)).unwrap_or(0)
        };
        Some(section(across, columns) + section(1.0 - y, rows) * columns)
    }
}

/// Who takes a click, after the block's two steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockStep {
    /// The block took it: `without_item` when `useWithoutItem` did (a door
    /// opening, a lever flipping), whose change the client predicts.
    Taken { swing: bool, without_item: bool },
    /// Nothing did: the item's turn.
    Item,
}

/// `performUseItemOn`'s steps before the item's: the block with the held
/// item, then without it for the main hand. Skipped by the caller while
/// sneaking with something in either hand.
#[must_use]
pub fn block_steps(click: &Click<'_>) -> BlockStep {
    match use_item_on(click) {
        Reply::Taken { swing } => {
            return BlockStep::Taken {
                swing,
                without_item: false,
            };
        }
        Reply::TryEmptyHand if click.main_hand => {
            if let Reply::Taken { swing } = use_without_item(click) {
                return BlockStep::Taken {
                    swing,
                    without_item: true,
                };
            }
        }
        Reply::TryEmptyHand | Reply::Pass | Reply::Fail => {}
    }
    BlockStep::Item
}
