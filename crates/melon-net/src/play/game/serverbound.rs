//! What the client sends about the player's state.

use anyhow::Result;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;
use std::io::Write;

use melon_protocol::packet;
use melon_protocol::varint::write_var_int;
use melon_world::sign::{LINES, SignSide};
use miraculix::cast::Cast;

/// `ServerboundSetCreativeModeSlotPacket`.
///
/// # Errors
///
/// When `buf` can't take the fields (it can: it's memory).
pub fn write_creative_slot(buf: &mut Vec<u8>, slot: i16, stack: &ItemStack) -> Result<()> {
    buf.write_all(&slot.to_be_bytes())?;
    ItemStackSerializer::from(stack.clone())
        .write_length_prefixed_with_version(buf, &pumpkin_data::packet::CURRENT_MC_VERSION)
        .map_err(|e| anyhow::anyhow!("item stack: {e}"))
}

/// `ServerboundSignUpdatePacket`: the lines, always four, go without a count.
///
/// # Errors
///
/// When `buf` can't take the fields (it can: it's memory).
pub fn write_sign_update(
    buf: &mut Vec<u8>,
    pos: [i32; 3],
    lines: &[String; LINES],
    side: SignSide,
) -> Result<()> {
    buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
    for line in lines {
        packet::write_string(buf, line)?;
    }
    Ok(write_var_int(buf, side.id())?)
}

/// `ServerboundContainerClickPacket`: `click` with the stacks it `changed`.
///
/// # Errors
///
/// When `buf` can't take the fields (it can: it's memory).
pub fn write_container_click(
    buf: &mut Vec<u8>,
    container: i32,
    state_id: i32,
    click: &melon_world::inventory::Click,
    changed: &[(i16, &ItemStack)],
    carried: &ItemStack,
) -> Result<()> {
    write_var_int(buf, container)?;
    write_var_int(buf, state_id)?;
    buf.write_all(&click.slot.to_be_bytes())?;
    buf.write_all(&click.button.to_be_bytes())?;
    write_var_int(buf, click.kind as i32)?;
    write_var_int(buf, changed.len().wrapping_as::<i32>())?;
    for (slot, stack) in changed {
        buf.write_all(&slot.to_be_bytes())?;
        write_hashed_stack(buf, stack)?;
    }
    write_hashed_stack(buf, carried)
}

/// `HashedStack`.
fn write_hashed_stack(buf: &mut Vec<u8>, stack: &ItemStack) -> Result<()> {
    if stack.is_empty() {
        return packet::write_bool(buf, false);
    }
    packet::write_bool(buf, true)?;
    write_var_int(buf, i32::from(stack.item.id))?;
    write_var_int(buf, i32::from(stack.item_count))?;
    let added: Vec<_> = stack
        .patch
        .iter()
        .filter_map(|(id, data)| Some((id, data.as_ref()?)))
        .collect();
    write_var_int(buf, added.len().wrapping_as::<i32>())?;
    for (id, data) in added {
        write_var_int(buf, i32::from(id.to_id()))?;
        buf.write_all(&data.get_hash().to_be_bytes())?;
    }
    let removed: Vec<_> = stack
        .patch
        .iter()
        .filter(|(_, data)| data.is_none())
        .collect();
    write_var_int(buf, removed.len().wrapping_as::<i32>())?;
    for (id, _) in removed {
        write_var_int(buf, i32::from(id.to_id()))?;
    }
    Ok(())
}

/// `ServerboundPlayerActionPacket.Action`, 26.4 numbering.
#[derive(Clone, Copy)]
pub enum PlayerAction {
    StartDestroyBlock = 0,
    ChangeDestroyDirection = 1,
    AbortDestroyBlock = 2,
    StopDestroyBlock = 3,
    DropAllItems = 4,
    DropItem = 5,
    ReleaseUseItem = 6,
    /// 26.4: the use stops without its release effect (the game was paused).
    CancelUseItem = 7,
    SwapItemWithOffhand = 8,
    /// A left click with a piercing weapon (a spear), in place of an attack.
    Stab = 9,
}

/// `ServerboundPlayerCommandPacket.Action`, 1.21.6+ numbering.
#[derive(Clone, Copy)]
pub enum PlayerCommand {
    /// The in-bed chat's Leave Bed.
    StopSleeping = 0,
    StartSprinting = 1,
    StopSprinting = 2,
    /// A jump on a ridden horse, its strength 0-100 in the packet's data.
    StartRidingJump = 3,
    /// The key that opens the inventory of a horse, donkey or llama the player rides.
    OpenInventory = 5,
    /// Jumping in the air with a glider on.
    StartFallFlying = 6,
}

/// A key of `ServerboundPlayerInputPacket`, in the order of its bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputKey {
    Forward,
    Backward,
    Left,
    Right,
    Jump,
    Sneak,
    Sprint,
}

/// `ServerboundPlayerInputPacket`'s flags.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct PlayerInput(u8);

impl PlayerInput {
    #[must_use]
    pub const fn on(self, key: InputKey) -> bool {
        self.0 & 1 << key as u8 != 0
    }

    /// These flags with `key` set to `on`.
    #[must_use]
    pub const fn with(self, key: InputKey, on: bool) -> Self {
        if on {
            Self(self.0 | 1 << key as u8)
        } else {
            Self(self.0 & !(1 << key as u8))
        }
    }

    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::PlayerCommand;

    /// The wire ids are the ordinals of 26.4's `ServerboundPlayerCommandPacket.Action`.
    #[test]
    fn player_commands_carry_vanillas_ordinals() {
        let ids = [
            PlayerCommand::StopSleeping,
            PlayerCommand::StartSprinting,
            PlayerCommand::StopSprinting,
            PlayerCommand::StartRidingJump,
            PlayerCommand::OpenInventory,
            PlayerCommand::StartFallFlying,
        ]
        .map(|command| command as i32);
        assert_eq!(ids, [0, 1, 2, 3, 5, 6]);
    }
}
