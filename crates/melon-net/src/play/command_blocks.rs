//! What the edit screen of a command block tells the server.

use std::io::Write;

use anyhow::Result;
use melon_protocol::packet;
use melon_protocol::varint::write_var_int;
use melon_world::command_block::Options;

use super::{Session, game};

/// `ServerboundSetCommandBlockPacket`'s flags.
const FLAG_TRACK_OUTPUT: u8 = 1;
const FLAG_CONDITIONAL: u8 = 2;
const FLAG_AUTOMATIC: u8 = 4;

impl Session {
    /// `ServerboundSetCommandBlockPacket`: the command block at `pos` as edited.
    pub fn send_set_command_block(
        &self,
        pos: [i32; 3],
        command: &str,
        track_output: bool,
        options: Options,
    ) {
        self.send(game::id::SB_SET_COMMAND_BLOCK, |buf| {
            write_set_command_block(buf, pos, command, track_output, options)
        });
    }

    /// `ServerboundSetCommandMinecartPacket`: the minecart `entity` as edited.
    pub fn send_set_command_minecart(&self, entity: i32, command: &str, track_output: bool) {
        self.send(game::id::SB_SET_COMMAND_MINECART, |buf| {
            write_var_int(buf, entity)?;
            packet::write_string(buf, command)?;
            packet::write_bool(buf, track_output)
        });
    }
}

fn write_set_command_block(
    buf: &mut Vec<u8>,
    pos: [i32; 3],
    command: &str,
    track_output: bool,
    options: Options,
) -> Result<()> {
    buf.write_all(&packet::pack_block_pos(pos).to_be_bytes())?;
    packet::write_string(buf, command)?;
    write_var_int(buf, options.mode.id())?;
    let flags = [
        (track_output, FLAG_TRACK_OUTPUT),
        (options.conditional, FLAG_CONDITIONAL),
        (options.automatic, FLAG_AUTOMATIC),
    ]
    .into_iter()
    .filter(|&(on, _)| on)
    .fold(0, |flags, (_, flag)| flags | flag);
    Ok(buf.write_all(&[flags])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_world::command_block::Mode;

    #[test]
    fn a_command_block_goes_as_position_command_mode_and_flags() {
        let mut buf = Vec::new();
        let options = Options {
            mode: Mode::Auto,
            conditional: false,
            automatic: true,
        };
        write_set_command_block(&mut buf, [1, 64, -2], "say", true, options).unwrap();
        let (pos, rest) = buf.split_at(8);
        assert_eq!(pos, packet::pack_block_pos([1, 64, -2]).to_be_bytes());
        assert_eq!(rest, [3, b's', b'a', b'y', 1, 0b101]);
    }
}
