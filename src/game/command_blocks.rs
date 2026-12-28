//! Editing a command block or a minecart with one: the edit screen opens on the
//! click (`LocalPlayer.openCommandBlock`), the server then says what the block
//! holds, and Done sends it back.

use super::InWorld;
use super::controls::WorldContext;
use melon_assets::i18n::Lang;
use melon_gui::overlay::command_block::{CommandBlockOverlay, CommandEdit, CommandHolder};
use melon_world::command_block::{CommandBlockTag, Mode, Options};

/// What was clicked and waits for its edit screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Clicked {
    Block([i32; 3]),
    Minecart(i32),
}

impl InWorld {
    /// `CommandBlock.useWithoutItem`: the block at `pos` was clicked, by a player
    /// who may edit command blocks if it is one.
    pub(super) fn click_command_block(&mut self, pos: [i32; 3]) {
        if self.command_options(pos, false).is_some() {
            self.menus.clicked_command = Some(Clicked::Block(pos));
        }
    }

    /// Opens the edit screen of the command block or minecart just clicked.
    pub(super) fn open_clicked_command(&mut self, ui: &WorldContext) {
        let overlay = match self.menus.clicked_command.take() {
            None => return,
            Some(Clicked::Block(pos)) => {
                let Some(options) = self.command_options(pos, false) else {
                    return;
                };
                CommandBlockOverlay::block(pos, options, ui.size)
            }
            Some(Clicked::Minecart(id)) => {
                let Some(block) = self
                    .entities
                    .get(id)
                    .and_then(|entity| entity.command_block.as_deref())
                else {
                    return;
                };
                CommandBlockOverlay::minecart(id, block, ui.size, ui.lang)
            }
        };
        self.open_overlay(Box::new(overlay), ui);
    }

    /// How the command block at `pos` runs; `None` when none is there.
    fn command_options(&self, [x, y, z]: [i32; 3], automatic: bool) -> Option<Options> {
        Options::of(self.level.block_state(x, y, z)?, automatic)
    }

    /// `ClientPacketListener.handleBlockEntityData` for a command block: only
    /// its open edit screen takes it.
    pub(super) fn receive_command_block(
        &mut self,
        pos: [i32; 3],
        tag: &CommandBlockTag,
        lang: &Lang,
    ) {
        let Some(options) = self.command_options(pos, tag.automatic) else {
            return;
        };
        if let Some(overlay) = &mut self.overlay
            && matches!(overlay.command_holder(), Some(CommandHolder::Block { pos: open, .. }) if open == pos)
        {
            overlay.receive_command_block(&tag.block, options, lang);
        }
    }

    /// `AbstractCommandBlockEditScreen.tick`: the screen closes once its block or
    /// minecart is gone (`BaseCommandBlock.isValid`).
    pub(super) fn tick_command_screen(&mut self, ui: &WorldContext) {
        let Some(holder) = self
            .overlay
            .as_ref()
            .and_then(|overlay| overlay.command_holder())
        else {
            return;
        };
        let valid = match holder {
            CommandHolder::Block { pos: [x, y, z], .. } => self
                .level
                .block_state(x, y, z)
                .is_some_and(|state| Mode::of(state).is_some()),
            CommandHolder::Minecart { entity } => self.entities.get(entity).is_some(),
        };
        if !valid {
            self.close_overlay(ui);
        }
    }

    /// `populateAndSendPacket`.
    pub(super) fn set_command(&mut self, edit: &CommandEdit) {
        let CommandEdit {
            holder,
            command,
            track_output,
        } = edit;
        let session = &self.joined.session;
        match *holder {
            CommandHolder::Block { pos, options } => {
                session.send_set_command_block(pos, command, *track_output, options);
            }
            CommandHolder::Minecart { entity } => {
                session.send_set_command_minecart(entity, command, *track_output);
                self.entities.set_track_output(entity, *track_output);
            }
        }
    }
}
