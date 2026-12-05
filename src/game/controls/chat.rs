//! Sending what was typed in the chat.

use crate::game::InWorld;
use crate::game::controls::WorldContext;
use melon_gui::text::{StyledText, TextStyle, colors};

impl InWorld {
    /// `ChatScreen.handleChatInput`: `sendCommand` or `sendChat`.
    ///
    /// Melon only: when the server refuses unsigned chat and this client can't sign,
    /// a red line says so and nothing is sent, where vanilla sends and the server
    /// answers with `chat.disabled.missingProfileKey`.
    pub fn send_chat(&mut self, message: &str, ui: &WorldContext) {
        if message.is_empty() {
            return;
        }
        let packet = if let Some(command) = message.strip_prefix('/') {
            let signable = self.commands.signable_arguments(command);
            if !signable.is_empty() && self.refuse_unsigned(ui) {
                return;
            }
            self.signing.secure.command(command, &signable)
        } else {
            if self.refuse_unsigned(ui) {
                return;
            }
            self.signing.secure.chat(message)
        };
        match packet {
            Ok(packet) => self.joined.session.send_prepared(packet),
            Err(error) => melon_base::warn!("failed to write a chat message: {error}"),
        }
    }

    /// Shows the red line when the server would refuse an unsigned message.
    fn refuse_unsigned(&mut self, ui: &WorldContext) -> bool {
        if !self.signing.blocks_unsigned() {
            return false;
        }
        let mut line = StyledText::default();
        line.push(
            ui.lang.get("melon.chat.signingRequired"),
            &TextStyle::colored(colors::RED),
        );
        self.chat.add_client_message(line, ui.font);
        true
    }
}
