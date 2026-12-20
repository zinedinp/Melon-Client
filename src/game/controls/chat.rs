//! Sending what was typed in the chat.

use crate::game::InWorld;
use crate::game::controls::WorldContext;
use crate::game::signing::Obstacle;
use melon_gui::screens::menu::sign_chat::sign_chat_screen;
use melon_gui::text::{StyledText, TextStyle, colors};
use melon_gui::widgets::dialog::DialogScreen;

impl InWorld {
    /// Melon only: the notice that this server takes signed chat alone, once per connection
    /// and again after a message wasn't sent for it. `None` when there is nothing to say.
    pub fn signing_question(&mut self) -> Option<DialogScreen> {
        if self.loading.is_some() || self.joined.session.signing_answer.is_some() {
            return None;
        }
        let can_sign = match self.signing.obstacle()? {
            Obstacle::TurnedOff => true,
            Obstacle::NoKeys => false,
            Obstacle::KeyPending => return None,
        };
        self.joined.session.signing_answer = Some(false);
        Some(sign_chat_screen(can_sign))
    }

    /// The notice's answer: signs until this connection ends, whatever the setting.
    pub fn sign_chat(&mut self) {
        self.joined.session.signing_answer = Some(true);
    }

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

    /// Shows the red line when the server would refuse an unsigned message, and asks again
    /// whether to sign.
    fn refuse_unsigned(&mut self, ui: &WorldContext) -> bool {
        let reason = match self.signing.obstacle() {
            None => return false,
            Some(Obstacle::TurnedOff) => {
                self.joined.session.signing_answer = None;
                "melon.chat.signingRequired"
            }
            Some(Obstacle::KeyPending) => "melon.chat.signingPending",
            Some(Obstacle::NoKeys) => "melon.chat.signingImpossible",
        };
        let mut line = StyledText::default();
        line.push(ui.lang.get(reason), &TextStyle::colored(colors::RED));
        self.chat.add_client_message(line, ui.font);
        true
    }
}
