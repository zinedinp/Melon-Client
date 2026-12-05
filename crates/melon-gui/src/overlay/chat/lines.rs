//! Messages into wrapped lines (`ChatComponent.addMessage`, `refreshTrimmedMessages`).

use super::message::Text;
use super::{Chat, Line, MAX_MESSAGES, Message, Source, Tag, TagIcon, now_ms};
use crate::text::font::Font;
use crate::text::{self, StyledText};
use melon_protocol::signing::MessageSignature;
use melon_settings::options::{ChatToggle, ChatVisibility};

impl Chat {
    /// `ChatComponent.addMessage`: whether it was shown. A player message restarts
    /// the chat delay (`ChatListener.previousMessageTime`).
    pub(super) fn show(
        &mut self,
        content: Text,
        signature: Option<MessageSignature>,
        source: Source,
        tag: Option<Tag>,
        font: &Font,
    ) -> bool {
        if !self.visible(source) {
            return false;
        }
        if source == Source::Player {
            self.previous_message_ms = now_ms();
        }
        // `logChatMessage`.
        let plain = content
            .colored
            .to_plain()
            .replace('\r', "\\r")
            .replace('\n', "\\n");
        match &tag {
            Some(tag) => println!("[{}] [CHAT] {plain}", tag.log),
            None => println!("[CHAT] {plain}"),
        }
        let message = Message {
            added: self.ticks,
            content,
            signature,
            source,
            tag,
        };
        self.add_lines(&message, font);
        self.messages.push_front(message);
        self.messages.truncate(MAX_MESSAGES);
        true
    }

    /// `ChatAbilities.selectVisibleMessages` for the visibility option.
    pub(super) fn visible(&self, source: Source) -> bool {
        match self.settings.visibility {
            ChatVisibility::Full => true,
            ChatVisibility::System => source != Source::Player,
            ChatVisibility::Hidden => source == Source::SystemClient,
        }
    }

    /// `ChatComponent.addMessageToDisplayQueue`. The chat only scrolls while it is
    /// open (`isChatFocused`), and closing it resets the scroll.
    pub(super) fn add_lines(&mut self, message: &Message, font: &Font) {
        // `GuiMessage.splitLines`: room for the icon, 4 pixels before it and 2 after.
        let icon_room = if message.tag.as_ref().is_some_and(|tag| tag.icon.is_some()) {
            TagIcon::SIZE + 4.0 + 2.0
        } else {
            0.0
        };
        let max_width = self.max_line_width() - icon_room;
        let colors = self.settings.toggles.on(ChatToggle::Colors);
        let lines = text::wrap_marked(font, message.content.shown(colors), max_width);
        let count = lines.len();
        for (i, (line, wrapped)) in lines.into_iter().enumerate() {
            if self.scroll > 0 {
                self.new_since_scroll = true;
                self.scroll_by(1);
            }
            // `ComponentRenderUtils.wrapComponents`: a continued line starts with a space.
            let content = if wrapped {
                let mut indented = StyledText::plain(" ");
                indented.spans.extend(line.spans);
                indented
            } else {
                line
            };
            self.lines.push_front(Line {
                content,
                added: message.added,
                tag: message.tag.clone(),
                end_of_entry: i == count - 1,
            });
        }
        self.lines.truncate(MAX_MESSAGES);
    }

    /// `refreshTrimmedMessages`.
    pub(super) fn rewrap(&mut self, font: &Font) {
        self.lines.clear();
        let messages = std::mem::take(&mut self.messages);
        for message in messages.iter().rev() {
            if self.visible(message.source) {
                self.add_lines(message, font);
            }
        }
        self.messages = messages;
    }
}
