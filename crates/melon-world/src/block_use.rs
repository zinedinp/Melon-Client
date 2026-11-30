//! What `useWithoutItem` does on the client for the blocks it changes there:
//! doors, trapdoors, fence gates and buttons. Their sound skips the player
//! on the server (`level.playSound(player, …)`), so the client plays it.

use pumpkin_data::Property;
use pumpkin_data::block_properties::DoubleBlockHalf;

use crate::block_placement::{Dir, Edit};

/// A block used with the empty hand.
#[derive(Clone, Debug, PartialEq)]
pub struct BlockUse {
    /// The states it sets, the clicked block first.
    pub changes: Vec<([i32; 3], u16)>,
    /// The sound the player hears itself, on the block source at volume 1.
    pub sound: Option<(&'static str, f32)>,
    /// `SUCCESS` (the client swings), not `CONSUME`.
    pub swing: bool,
}

/// `BlockSetType`: whose sounds a door, trapdoor or button makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetType {
    Wood,
    Cherry,
    Bamboo,
    Nether,
    Copper,
    Stone,
}

impl SetType {
    fn of(name: &str) -> SetType {
        if name.contains("copper") {
            SetType::Copper
        } else if name.starts_with("cherry_") {
            SetType::Cherry
        } else if name.starts_with("bamboo_") {
            SetType::Bamboo
        } else if name.starts_with("crimson_") || name.starts_with("warped_") {
            SetType::Nether
        } else if name.starts_with("stone_") || name.starts_with("polished_blackstone_") {
            SetType::Stone
        } else {
            SetType::Wood
        }
    }

    /// `doorOpen` and `doorClose`.
    fn door(self, open: bool) -> &'static str {
        match (self, open) {
            (SetType::Wood | SetType::Stone, true) => "block.wooden_door.open",
            (SetType::Wood | SetType::Stone, false) => "block.wooden_door.close",
            (SetType::Cherry, true) => "block.cherry_wood_door.open",
            (SetType::Cherry, false) => "block.cherry_wood_door.close",
            (SetType::Bamboo, true) => "block.bamboo_wood_door.open",
            (SetType::Bamboo, false) => "block.bamboo_wood_door.close",
            (SetType::Nether, true) => "block.nether_wood_door.open",
            (SetType::Nether, false) => "block.nether_wood_door.close",
            (SetType::Copper, true) => "block.copper_door.open",
            (SetType::Copper, false) => "block.copper_door.close",
        }
    }

    /// `trapdoorOpen` and `trapdoorClose`.
    fn trapdoor(self, open: bool) -> &'static str {
        match (self, open) {
            (SetType::Wood | SetType::Stone, true) => "block.wooden_trapdoor.open",
            (SetType::Wood | SetType::Stone, false) => "block.wooden_trapdoor.close",
            (SetType::Cherry, true) => "block.cherry_wood_trapdoor.open",
            (SetType::Cherry, false) => "block.cherry_wood_trapdoor.close",
            (SetType::Bamboo, true) => "block.bamboo_wood_trapdoor.open",
            (SetType::Bamboo, false) => "block.bamboo_wood_trapdoor.close",
            (SetType::Nether, true) => "block.nether_wood_trapdoor.open",
            (SetType::Nether, false) => "block.nether_wood_trapdoor.close",
            (SetType::Copper, true) => "block.copper_trapdoor.open",
            (SetType::Copper, false) => "block.copper_trapdoor.close",
        }
    }

    /// `buttonClickOn`.
    fn button_on(self) -> &'static str {
        match self {
            SetType::Wood => "block.wooden_button.click_on",
            SetType::Cherry => "block.cherry_wood_button.click_on",
            SetType::Bamboo => "block.bamboo_wood_button.click_on",
            SetType::Nether => "block.nether_wood_button.click_on",
            SetType::Copper | SetType::Stone => "block.stone_button.click_on",
        }
    }
}

/// `WoodType.fenceGateOpen` and `fenceGateClose`.
fn fence_gate(name: &str, open: bool) -> &'static str {
    match (SetType::of(name), open) {
        (SetType::Cherry, true) => "block.cherry_wood_fence_gate.open",
        (SetType::Cherry, false) => "block.cherry_wood_fence_gate.close",
        (SetType::Bamboo, true) => "block.bamboo_wood_fence_gate.open",
        (SetType::Bamboo, false) => "block.bamboo_wood_fence_gate.close",
        (SetType::Nether, true) => "block.nether_wood_fence_gate.open",
        (SetType::Nether, false) => "block.nether_wood_fence_gate.close",
        (_, true) => "block.fence_gate.open",
        (_, false) => "block.fence_gate.close",
    }
}

fn open_of(edit: &Edit) -> Option<bool> {
    edit.find(|p| match p {
        Property::Open(open) => Some(open),
        _ => None,
    })
}

fn powered_of(edit: &Edit) -> Option<bool> {
    edit.find(|p| match p {
        Property::Powered(powered) => Some(powered),
        _ => None,
    })
}

/// `useWithoutItem` of the block at `pos` on the client; `None` for blocks
/// this doesn't predict. `yaw` is the player's in degrees, `random` gives
/// `nextFloat`.
pub fn use_without_item(
    blocks: &dyn Fn([i32; 3]) -> u16,
    pos: [i32; 3],
    yaw: f32,
    random: &mut dyn FnMut() -> f32,
) -> Option<BlockUse> {
    let state = blocks(pos);
    let mut edit = Edit::of_state(state);
    let name = edit.block.name;
    if name.starts_with("iron_") {
        return None;
    }
    let mut varied = || random() * 0.1 + 0.9;
    let half = edit.find(|p| match p {
        Property::DoubleBlockHalf(half) => Some(half),
        _ => None,
    });
    if let Some(half) = half
        && name.ends_with("_door")
    {
        // `DoorBlock.useWithoutItem`; the other half follows in `updateShape`.
        let open = !open_of(&edit)?;
        edit.set(Property::Open(open));
        let mut changes = vec![(pos, edit.state())];
        let other = match half {
            DoubleBlockHalf::Lower => Dir::Up,
            DoubleBlockHalf::Upper => Dir::Down,
        }
        .offset(pos);
        let mut partner = Edit::of_state(blocks(other));
        if std::ptr::eq(partner.block, edit.block)
            && partner.has(|p| matches!(p, Property::DoubleBlockHalf(h) if h != half))
        {
            partner.set(Property::Open(open));
            changes.push((other, partner.state()));
        }
        let sound = SetType::of(name).door(open);
        return Some(BlockUse {
            changes,
            sound: Some((sound, varied())),
            swing: true,
        });
    }
    if name.ends_with("_trapdoor") {
        // `TrapDoorBlock.toggle`.
        let open = !open_of(&edit)?;
        edit.set(Property::Open(open));
        return Some(BlockUse {
            changes: vec![(pos, edit.state())],
            sound: Some((SetType::of(name).trapdoor(open), varied())),
            swing: true,
        });
    }
    if name.ends_with("_fence_gate") {
        // `FenceGateBlock.useWithoutItem`: opens away from the player.
        let open = !open_of(&edit)?;
        if open {
            let looking = Dir::from_y_rot(f64::from(yaw));
            if edit.facing() == Some(looking.opposite()) {
                edit.set_facing(looking);
            }
        }
        edit.set(Property::Open(open));
        return Some(BlockUse {
            changes: vec![(pos, edit.state())],
            sound: Some((fence_gate(name, open), varied())),
            swing: true,
        });
    }
    if name.ends_with("_button") {
        // `ButtonBlock.useWithoutItem`: a pressed button consumes the click.
        if powered_of(&edit)? {
            return Some(BlockUse {
                changes: Vec::new(),
                sound: None,
                swing: false,
            });
        }
        edit.set(Property::Powered(true));
        return Some(BlockUse {
            changes: vec![(pos, edit.state())],
            sound: Some((SetType::of(name).button_on(), 1.0)),
            swing: true,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;

    fn with(block: &'static Block, props: &[Property]) -> u16 {
        let mut edit = Edit::default_of(block);
        for &p in props {
            edit.set(p);
        }
        edit.state()
    }

    fn open(state: u16) -> bool {
        open_of(&Edit::of_state(state)).expect("open")
    }

    #[test]
    fn a_door_opens_both_halves_with_its_set_types_sound() {
        let lower = with(
            &Block::CHERRY_DOOR,
            &[Property::DoubleBlockHalf(DoubleBlockHalf::Lower)],
        );
        let upper = with(
            &Block::CHERRY_DOOR,
            &[Property::DoubleBlockHalf(DoubleBlockHalf::Upper)],
        );
        let blocks = |p: [i32; 3]| match p {
            [0, 64, 0] => lower,
            [0, 65, 0] => upper,
            _ => 0,
        };
        let used = use_without_item(&blocks, [0, 65, 0], 0.0, &mut || 0.5).expect("use");
        assert_eq!(used.changes.len(), 2);
        assert_eq!(used.changes[0].0, [0, 65, 0]);
        assert_eq!(used.changes[1].0, [0, 64, 0]);
        assert!(used.changes.iter().all(|&(_, s)| open(s)));
        assert_eq!(used.sound, Some(("block.cherry_wood_door.open", 0.95)));
        assert!(used.swing);
    }

    #[test]
    fn an_open_trapdoor_closes() {
        let state = with(&Block::OAK_TRAPDOOR, &[Property::Open(true)]);
        let used = use_without_item(&|_| state, [0; 3], 0.0, &mut || 0.0).expect("use");
        assert!(!open(used.changes[0].1));
        assert_eq!(used.sound, Some(("block.wooden_trapdoor.close", 0.9)));
    }

    #[test]
    fn copper_doors_sound_like_copper() {
        let state = with(&Block::WAXED_EXPOSED_COPPER_TRAPDOOR, &[]);
        let used = use_without_item(&|_| state, [0; 3], 0.0, &mut || 0.0).expect("use");
        assert_eq!(used.sound.map(|s| s.0), Some("block.copper_trapdoor.open"));
    }

    #[test]
    fn iron_doors_are_not_opened_by_hand() {
        let state = with(&Block::IRON_DOOR, &[]);
        assert!(use_without_item(&|_| state, [0; 3], 0.0, &mut || 0.0).is_none());
    }

    #[test]
    fn a_fence_gate_opens_away_from_the_player() {
        // Facing south, looked at from the south (the player faces north).
        let state = with(
            &Block::CRIMSON_FENCE_GATE,
            &[Property::Facing(Dir::South.facing())],
        );
        let used = use_without_item(&|_| state, [0; 3], 180.0, &mut || 0.0).expect("use");
        let edit = Edit::of_state(used.changes[0].1);
        assert_eq!(edit.facing(), Some(Dir::North));
        assert!(open(used.changes[0].1));
        assert_eq!(
            used.sound.map(|s| s.0),
            Some("block.nether_wood_fence_gate.open")
        );
    }

    #[test]
    fn a_pressed_button_only_consumes_the_click() {
        let up = with(&Block::STONE_BUTTON, &[]);
        let used = use_without_item(&|_| up, [0; 3], 0.0, &mut || 0.0).expect("use");
        assert_eq!(used.sound, Some(("block.stone_button.click_on", 1.0)));
        let down = used.changes[0].1;
        let again = use_without_item(&|_| down, [0; 3], 0.0, &mut || 0.0).expect("use");
        assert!(again.changes.is_empty() && again.sound.is_none() && !again.swing);
    }
}
