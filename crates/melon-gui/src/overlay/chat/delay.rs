//! The chat delay (`ChatListener`'s queue) and what accepting a message does.

use super::message::Ack;
use super::{Chat, Delayed};
use crate::text::font::Font;
use melon_protocol::signing::MessageSignature;

impl Chat {
    /// `ChatListener.Message.accept`: whether it was shown.
    pub(super) fn show_delayed(&mut self, message: Delayed, font: &Font) -> bool {
        let shown = message.content.is_some_and(|content| {
            self.show(
                content,
                message.signature,
                message.source,
                message.tag,
                font,
            )
        });
        match message.ack {
            Ack::None => {}
            Ack::IfShown(signature) => self.processed.push((signature, shown)),
            Ack::Hidden(signature) => self.processed.push((signature, false)),
        }
        if shown && let Some(logged) = message.logged {
            self.log.push(logged);
        }
        shown
    }

    /// `ChatListener.flushQueue`.
    pub(super) fn flush_delayed(&mut self, font: &Font) {
        while let Some(message) = self.delayed.pop_front() {
            self.show_delayed(message, font);
        }
        self.previous_message_ms = 0;
    }

    /// Delayed messages waiting, for the `chat.queue` line.
    pub(crate) fn queue_size(&self) -> usize {
        self.delayed.len()
    }

    /// `ChatScreen`'s queue line: shows the next delayed message now.
    pub(crate) fn accept_next_delayed(&mut self, font: &Font) {
        if let Some(message) = self.delayed.pop_front() {
            self.show_delayed(message, font);
        }
    }

    /// The signed messages accepted since the last call, for `SecureChat::mark_processed`.
    pub fn take_processed(&mut self) -> Vec<(MessageSignature, bool)> {
        std::mem::take(&mut self.processed)
    }

    /// `ChatListener.handleMessage`: straight in, or behind the delay.
    pub(super) fn queue(&mut self, message: Delayed, font: &Font) {
        if self.settings.delay > 0.0 {
            self.delayed.push_back(message);
        } else {
            self.show_delayed(message, font);
        }
    }
}
