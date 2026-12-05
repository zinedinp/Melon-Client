//! Chat, titles and the messages the game itself sends.

use crate::game::InWorld;
use melon_assets::i18n::Lang;
use melon_gui::overlay::chat::Sender;
use melon_gui::text::{StyledText, font::Font};
use melon_net::play::chat::ChatEvent;
use melon_net::play::chat::secure::Received;
use melon_protocol::component::Component;

impl InWorld {
    pub(in crate::game) fn receive_chat(&mut self, event: ChatEvent, lang: &Lang, font: &Font) {
        match event {
            ChatEvent::Suggestions(suggestions) => {
                if let Some(overlay) = &mut self.overlay {
                    overlay.receive_suggestions(suggestions, lang);
                }
            }
            ChatEvent::Title(c) => self.hud.set_title(StyledText::from_component(&c, lang)),
            ChatEvent::Subtitle(c) => {
                self.hud.set_subtitle(StyledText::from_component(&c, lang));
            }
            ChatEvent::TitleTimes {
                fade_in,
                stay,
                fade_out,
            } => self.hud.set_title_times(fade_in, stay, fade_out),
            ChatEvent::ClearTitles { reset } => self.hud.clear_titles(reset),
            // `handleSystemMessage`: a line naming a hidden player as `<name>`.
            ChatEvent::System {
                content,
                overlay: false,
            } if self.names_hidden_player(&content, lang) => {}
            ChatEvent::Player(chat) => {
                // `handlePlayerChat`.
                let received = self.signing.secure.receive(*chat);
                let sender = match &received {
                    Received::Message(message) => message.sender(),
                    Received::Error { sender, .. } => *sender,
                };
                let name = self
                    .players
                    .get(&sender)
                    .map_or_else(String::new, |player| player.name.clone());
                let sender = Sender {
                    name: &name,
                    blocked: melon_net::social::manager().hides_chat_of(sender, self.uuid)
                        || melon_net::friends::is_friend_only_restricted(sender, Some(self.uuid)),
                };
                self.chat.receive_player(received, sender, lang, font);
                self.flush_processed();
            }
            ChatEvent::Delete(packed) => {
                if let Some(signature) = self.signing.secure.delete(&packed) {
                    self.chat.delete(signature, lang, font);
                } else {
                    // Vanilla disconnects (`INVALID_PACKET`).
                    melon_base::warn!("chat deletion for an unknown signature");
                }
            }
            event => {
                if let Some(message) = self.chat.receive(event, lang, font) {
                    self.hud.set_overlay_message(message);
                }
            }
        }
    }

    /// `handleSystemMessage`'s checks on `guessChatUUID`, the player named between
    /// the first `<` and the next `>`: blocked with `hideMatchedNames` on, or
    /// `isFriendOnlyRestricted`.
    fn names_hidden_player(&self, content: &Component, lang: &Lang) -> bool {
        let plain = StyledText::from_component(content, lang).to_plain();
        let Some(mention) = plain
            .split_once('<')
            .and_then(|(_, rest)| rest.split_once('>'))
            .map(|(name, _)| name)
        else {
            return false;
        };
        let guessed = {
            let social = melon_net::social::manager();
            let guessed = social.discovered_uuid(mention);
            if self.chat.hides_matched_names() && social.hides_chat_of(guessed, self.uuid) {
                return true;
            }
            guessed
        };
        !guessed.is_nil() && melon_net::friends::is_friend_only_restricted(guessed, Some(self.uuid))
    }

    /// `markMessageAsProcessed` for what the chat accepted, sending the
    /// acknowledgement once enough are pending.
    pub(in crate::game) fn flush_processed(&mut self) {
        for (signature, shown) in self.chat.take_processed() {
            if let Some(packet) = self.signing.secure.mark_processed(&signature, shown) {
                self.joined.session.send_prepared(packet);
            }
        }
    }

    /// `NO_RESPAWN_BLOCK_AVAILABLE`: `LocalPlayer.sendSystemMessage`, a
    /// system message in the chat.
    pub(super) fn no_respawn_block(&mut self, lang: &Lang, font: &Font) {
        let content = Component::translatable("block.minecraft.spawn.not_valid", Vec::new());
        self.receive_chat(
            ChatEvent::System {
                content,
                overlay: false,
            },
            lang,
            font,
        );
    }
}
