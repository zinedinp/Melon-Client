//! Sending what was typed in the chat.

use crate::game::InWorld;

impl InWorld {
    /// `ChatScreen.handleChatInput`.
    pub fn send_chat(&mut self, message: &str) {
        if message.is_empty() {
            return;
        }
        if let Some(command) = message.strip_prefix('/') {
            self.joined.session.send_command(command);
        } else {
            let offset = self.chat.take_offset();
            self.joined.session.send_chat(message, offset);
        }
    }
}
