//! Deleting messages (`handleDeleteChat`, `deleteMessageOrDelay`).

use super::message::Text;
use super::{Chat, DELETE_AFTER, Deletion, Source, Tag};
use crate::text::font::Font;
use crate::text::{StyledText, TextStyle, colors};
use melon_assets::i18n::Lang;
use melon_protocol::signing::MessageSignature;

impl Chat {
    /// `ClientPacketListener.handleDeleteChat`, once `SecureChat` found the signature:
    /// from the delay queue, or from the chat.
    pub fn delete(&mut self, signature: MessageSignature, lang: &Lang, font: &Font) {
        let queued = self.delayed.len();
        self.delayed
            .retain(|m| m.signature.as_deref() != Some(&*signature));
        let marker = lang.get("chat.deleted_marker");
        if self.delayed.len() == queued
            && let Some(after) = self.delete_or_delay(&signature, marker, font)
        {
            self.deletions.push(Deletion {
                signature,
                after,
                marker: marker.to_owned(),
            });
        }
    }

    /// `processMessageDeletionQueue`.
    pub(super) fn process_deletions(&mut self, font: &Font) {
        let mut deletions = std::mem::take(&mut self.deletions);
        deletions.retain(|d| {
            self.ticks < d.after
                || self
                    .delete_or_delay(&d.signature, &d.marker, font)
                    .is_some()
        });
        self.deletions = deletions;
    }

    /// `ChatComponent.deleteMessageOrDelay`: the tick it may be deleted at, while too young.
    pub(super) fn delete_or_delay(
        &mut self,
        signature: &[u8; 256],
        marker: &str,
        font: &Font,
    ) -> Option<u32> {
        let message = self
            .messages
            .iter_mut()
            .find(|m| m.signature.as_deref() == Some(signature))?;
        let after = message.added.wrapping_add(DELETE_AFTER);
        if self.ticks < after {
            return Some(after);
        }
        // `createDeletedMarker`.
        let style = TextStyle {
            color: Some(colors::GRAY),
            formats: melon_assets::text::Formats::default()
                .with(melon_assets::text::Format::Italic),
            ..TextStyle::default()
        };
        let mut content = StyledText::default();
        content.push(marker, &style);
        message.content = Text::styled(content);
        message.signature = None;
        message.source = Source::SystemServer;
        message.tag = Some(Tag::system());
        self.rewrap(font);
        None
    }
}
