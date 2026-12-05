//! Vanilla's chat on the client.

mod draw;
pub mod history;
pub mod input;

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;

use melon_protocol::component::{Component, Contents};

use crate::text::font::Font;
use crate::text::{self, StyledText, TextStyle, colors};
use history::CommandHistory;
use melon_assets::i18n::Lang;
use melon_net::play::chat::{BoundChatType, ChatEvent, ChatTypes, CompletionAction};
use melon_settings::options::ChatToggle;
use melon_settings::options::{ChatSettings, ChatVisibility};
use miraculix::cast::Cast;

/// `ChatComponent.MAX_CHAT_HISTORY`.
const MAX_MESSAGES: usize = 100;
/// `ChatComponent.BOTTOM_MARGIN`.
const BOTTOM_MARGIN: f32 = 40.0;
/// `LastSeenMessagesTracker`: acknowledge once this many are pending.
const ACK_THRESHOLD: i32 = 64;
/// `GuiMessageTag`'s indicator colours.
const SYSTEM_INDICATOR: [f32; 3] = [208.0 / 255.0; 3];

/// `GuiMessageSource`: what the chat visibility option filters on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Player,
    SystemServer,
    SystemClient,
}

/// `ChatComponent.deleteMessageOrDelay`: a message can be deleted this many ticks after it came.
const DELETE_AFTER: u32 = 60;

/// `GuiMessageTag`: the bar left of a message and its tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub indicator: [f32; 3],
    /// Translation key of the tooltip.
    pub text: &'static str,
    /// `logTag`.
    log: &'static str,
}

impl Tag {
    /// `GuiMessageTag.system`.
    fn system() -> Self {
        Self {
            indicator: SYSTEM_INDICATOR,
            text: "chat.tag.system",
            log: "System",
        }
    }

    /// `GuiMessageTag.systemSinglePlayer`.
    fn system_single_player() -> Self {
        Self {
            indicator: SYSTEM_INDICATOR,
            text: "chat.tag.system_single_player",
            log: "System",
        }
    }

    fn not_secure() -> Self {
        Self {
            indicator: SYSTEM_INDICATOR,
            text: "chat.tag.not_secure",
            log: "Not Secure",
        }
    }
}

/// A message's text, and the same without its `§` codes for chat colours off.
#[derive(Clone, Debug)]
struct Text {
    colored: StyledText,
    /// `None` when stripping changes nothing.
    stripped: Option<StyledText>,
}

impl Text {
    fn from_component(component: &Component, lang: &Lang) -> Self {
        let colored = StyledText::from_component(component, lang);
        let stripped = StyledText::from_component_stripped(component, lang);
        Self {
            stripped: (stripped != colored).then_some(stripped),
            colored,
        }
    }

    /// Text that has no `§` codes left to strip.
    fn styled(colored: StyledText) -> Self {
        Self {
            colored,
            stripped: None,
        }
    }

    /// `ComponentRenderUtils.stripColor`.
    fn shown(&self, colors: bool) -> &StyledText {
        match &self.stripped {
            Some(stripped) if !colors => stripped,
            _ => &self.colored,
        }
    }
}

/// `GuiMessage`.
#[derive(Clone, Debug)]
struct Message {
    added: u32,
    content: Text,
    signature: Option<Box<[u8; 256]>>,
    source: Source,
    tag: Option<Tag>,
}

/// `GuiMessage.Line`: one wrapped line of a message.
#[derive(Clone, Debug)]
pub struct Line {
    pub content: StyledText,
    pub added: u32,
    pub tag: Option<Tag>,
    pub end_of_entry: bool,
}

/// `ChatComponent.DelayedMessageDeletion`, with the marker's text in the language of the time.
struct Deletion {
    signature: Box<[u8; 256]>,
    after: u32,
    marker: String,
}

/// A message held back by the chat delay (`ChatListener.Message`).
struct Delayed {
    content: Text,
    signature: Option<Box<[u8; 256]>>,
    source: Source,
    tag: Option<Tag>,
}

pub struct Chat {
    messages: VecDeque<Message>,
    lines: VecDeque<Line>,
    scroll: usize,
    new_since_scroll: bool,
    /// Sent messages and commands, for the up and down keys.
    pub history: CommandHistory,
    /// An unsent message kept for the next opening (`latestDraft`).
    pub draft: Option<String>,
    delayed: VecDeque<Delayed>,
    previous_message_ms: u128,
    /// `messageDeletionQueue`: signatures to delete once their message is old enough.
    deletions: Vec<Deletion>,
    /// `LastSeenMessagesTracker.offset`.
    pending_acks: i32,
    /// `ClientSuggestionProvider.customCompletionSuggestions`.
    custom_completions: HashSet<String>,
    /// `Hud.getGuiTicks`.
    ticks: u32,
    types: ChatTypes,
    /// This player on its own integrated server, whose messages are trusted
    /// (`ChatListener.isSenderLocalPlayer`).
    local_player: Option<uuid::Uuid>,
    settings: ChatSettings,
}

impl Chat {
    #[must_use]
    pub fn new(
        types: ChatTypes,
        local_player: Option<uuid::Uuid>,
        game_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            messages: VecDeque::new(),
            lines: VecDeque::new(),
            scroll: 0,
            new_since_scroll: false,
            history: CommandHistory::load(game_dir),
            draft: None,
            delayed: VecDeque::new(),
            previous_message_ms: 0,
            deletions: Vec::new(),
            pending_acks: 0,
            custom_completions: HashSet::new(),
            ticks: 0,
            types,
            local_player,
            settings: ChatSettings::default(),
        }
    }

    #[must_use]
    pub fn ticks(&self) -> u32 {
        self.ticks
    }

    /// The options changed: filter and wrap again (`rescaleChat`).
    pub fn set_settings(&mut self, settings: &ChatSettings, font: &Font) {
        if *settings != self.settings {
            if settings.delay <= 0.0 && self.settings.delay > 0.0 {
                self.flush_delayed(font);
            }
            self.settings = settings.clone();
            self.reset_scroll();
            self.rewrap(font);
        }
    }

    /// `ChatListener.tick` and `Hud.tick`: once a game tick, `paused` in a paused singleplayer game.
    pub fn tick(&mut self, font: &Font, paused: bool) {
        let delay_ms = (self.settings.delay * 1000.0).saturating_as::<u128>();
        if paused {
            if delay_ms > 0 {
                self.previous_message_ms += 50;
            }
            return;
        }
        if delay_ms == 0 {
            if !self.delayed.is_empty() {
                self.flush_delayed(font);
            }
        } else if now_ms() >= self.previous_message_ms + delay_ms {
            while let Some(message) = self.delayed.pop_front() {
                if self.show_delayed(message, font) {
                    break;
                }
            }
        }
        self.ticks = self.ticks.wrapping_add(1);
        if !self.deletions.is_empty() {
            self.process_deletions(font);
        }
    }

    /// `ChatListener.Message.accept`: whether it was shown.
    fn show_delayed(&mut self, message: Delayed, font: &Font) -> bool {
        self.show(
            message.content,
            message.signature,
            message.source,
            message.tag,
            font,
        )
    }

    /// `ChatListener.flushQueue`.
    fn flush_delayed(&mut self, font: &Font) {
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

    /// Takes the pending acknowledgement count once it is due.
    pub fn take_ack(&mut self) -> Option<i32> {
        (self.pending_acks > ACK_THRESHOLD).then(|| std::mem::take(&mut self.pending_acks))
    }

    /// The acknowledgements to send along with a chat message.
    pub fn take_offset(&mut self) -> i32 {
        std::mem::take(&mut self.pending_acks)
    }

    /// A chat packet from the server.
    pub fn receive(&mut self, event: ChatEvent, lang: &Lang, font: &Font) -> Option<StyledText> {
        match event {
            ChatEvent::System { content, overlay } => {
                if overlay {
                    return Some(StyledText::from_component(&content, lang));
                }
                // `handleSystemMessage` → `addServerSystemMessage`: never delayed.
                self.show(
                    Text::from_component(&content, lang),
                    None,
                    Source::SystemServer,
                    Some(Tag::system_single_player()),
                    font,
                );
            }
            ChatEvent::ActionBar(content) => {
                return Some(StyledText::from_component(&content, lang));
            }
            ChatEvent::Disguised { message, bound } => {
                let content = self.decorate(&bound, &message, lang);
                self.queue(content, None, Source::Player, Some(Tag::system()), font);
            }
            ChatEvent::Player {
                sender,
                signature,
                message,
                unsigned_content,
                fully_filtered,
                bound,
            } => {
                if signature.is_some() {
                    self.pending_acks += 1;
                }
                if fully_filtered {
                    return None;
                }
                let secure = self.local_player == Some(sender) || signature.is_some();
                if self.settings.toggles.on(ChatToggle::OnlyShowSecureChat) && !secure {
                    return None;
                }
                let body = match unsigned_content {
                    Some(content) if !self.settings.toggles.on(ChatToggle::OnlyShowSecureChat) => {
                        content
                    }
                    _ => Component::text(message),
                };
                let content = self.decorate(&bound, &body, lang);
                let tag = (!secure).then(Tag::not_secure);
                self.queue(content, signature, Source::Player, tag, font);
            }
            ChatEvent::Delete(signature) => self.handle_delete(signature, lang, font),
            ChatEvent::CustomCompletions { action, entries } => {
                // `modifyCustomCompletions`.
                match action {
                    CompletionAction::Add => self.custom_completions.extend(entries),
                    CompletionAction::Remove => {
                        for entry in &entries {
                            self.custom_completions.remove(entry);
                        }
                    }
                    CompletionAction::Set => {
                        self.custom_completions = entries.into_iter().collect();
                    }
                }
            }
            ChatEvent::Suggestions(_)
            | ChatEvent::Title(_)
            | ChatEvent::Subtitle(_)
            | ChatEvent::TitleTimes { .. }
            | ChatEvent::ClearTitles { .. } => {}
        }
        None
    }

    /// `ChatType.Bound.decorate`.
    fn decorate(&self, bound: &BoundChatType, content: &Component, lang: &Lang) -> Text {
        let decoration = self.types.get(bound.chat_type);
        let args: Vec<Component> = decoration
            .parameters
            .iter()
            .map(|param| match param.as_str() {
                "sender" => bound.sender_name.clone(),
                "target" => bound
                    .target_name
                    .clone()
                    .unwrap_or_else(|| Component::text("")),
                _ => content.clone(),
            })
            .collect();
        let component = Component::new(Contents::Translatable {
            key: decoration.translation_key.clone(),
            fallback: None,
            args,
        })
        .with_style(decoration.style.clone().unwrap_or_default());
        Text::from_component(&component, lang)
    }

    /// `ChatComponent.addClientSystemMessage`.
    pub fn add_client_message(&mut self, content: StyledText, font: &Font) {
        self.show(
            Text::styled(content),
            None,
            Source::SystemClient,
            Some(Tag::system_single_player()),
            font,
        );
    }

    /// `ChatListener.handleMessage`: straight in, or behind the delay.
    fn queue(
        &mut self,
        content: Text,
        signature: Option<Box<[u8; 256]>>,
        source: Source,
        tag: Option<Tag>,
        font: &Font,
    ) {
        if self.settings.delay > 0.0 {
            self.delayed.push_back(Delayed {
                content,
                signature,
                source,
                tag,
            });
        } else {
            self.show(content, signature, source, tag, font);
        }
    }

    /// `ChatComponent.addMessage`: whether it was shown. A player message restarts
    /// the chat delay (`ChatListener.previousMessageTime`).
    fn show(
        &mut self,
        content: Text,
        signature: Option<Box<[u8; 256]>>,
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
    fn visible(&self, source: Source) -> bool {
        match self.settings.visibility {
            ChatVisibility::Full => true,
            ChatVisibility::System => source != Source::Player,
            ChatVisibility::Hidden => source == Source::SystemClient,
        }
    }

    /// `ChatComponent.addMessageToDisplayQueue`. The chat only scrolls while it is
    /// open (`isChatFocused`), and closing it resets the scroll.
    fn add_lines(&mut self, message: &Message, font: &Font) {
        let max_width = self.max_line_width();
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

    /// `ChatComponent.clearMessages(false)` (F3+D).
    pub fn clear_messages(&mut self) {
        // `flushQueue` shows the delayed messages, which the clear then drops.
        self.delayed.clear();
        self.previous_message_ms = 0;
        self.deletions.clear();
        self.messages.clear();
        self.lines.clear();
    }

    /// `refreshTrimmedMessages`.
    fn rewrap(&mut self, font: &Font) {
        self.lines.clear();
        let messages = std::mem::take(&mut self.messages);
        for message in messages.iter().rev() {
            if self.visible(message.source) {
                self.add_lines(message, font);
            }
        }
        self.messages = messages;
    }

    /// `ClientPacketListener.handleDeleteChat`: from the delay queue, or from the chat.
    fn handle_delete(&mut self, signature: Box<[u8; 256]>, lang: &Lang, font: &Font) {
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
    fn process_deletions(&mut self, font: &Font) {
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
    fn delete_or_delay(&mut self, signature: &[u8; 256], marker: &str, font: &Font) -> Option<u32> {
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

    /// The server's words for Tab outside commands.
    pub(crate) fn custom_completions(&self) -> impl Iterator<Item = &String> {
        self.custom_completions.iter()
    }

    /// `addRecentChat`.
    pub(crate) fn add_recent(&mut self, message: &str) {
        self.history.add(message);
    }

    pub(crate) fn reset_scroll(&mut self) {
        self.scroll = 0;
        self.new_since_scroll = false;
    }

    /// `scrollChat`: positive scrolls back in time.
    pub(crate) fn scroll_by(&mut self, lines: i32) {
        let max =
            self.lines.len().wrapping_as::<i32>() - self.lines_per_page(true).wrapping_as::<i32>();
        let pos = (self.scroll.wrapping_as::<i32>() + lines).min(max).max(0);
        self.scroll = pos.wrapping_as::<usize>();
        if pos == 0 {
            self.new_since_scroll = false;
        }
    }

    fn scale(&self) -> f32 {
        self.settings.scale.nearest_as::<f32>()
    }

    /// `getWidth`: 40 to 320 pixels.
    fn width(&self) -> f32 {
        (self.settings.width * 280.0 + 40.0)
            .floor()
            .nearest_as::<f32>()
    }

    /// `getHeight`: 20 to 180 pixels.
    fn height(&self, focused: bool) -> f32 {
        let pct = if focused {
            self.settings.height_focused
        } else {
            self.settings.height_unfocused
        };
        (pct * 160.0 + 20.0).floor().nearest_as::<f32>()
    }

    fn max_line_width(&self) -> f32 {
        let scale = self.scale();
        if scale <= 0.0 {
            return self.width();
        }
        (self.width() / scale).floor()
    }

    fn line_height(&self) -> f32 {
        ((9.0 * (self.settings.line_spacing + 1.0)).saturating_as::<i32>()).nearest_as::<f32>()
    }

    pub(crate) fn lines_per_page(&self, focused: bool) -> usize {
        (self.height(focused) / self.line_height())
            .max(1.0)
            .saturating_as::<usize>()
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_net::play::chat::BoundChatType;

    fn font() -> Font {
        Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new())
    }

    fn player(signature: u8) -> ChatEvent {
        ChatEvent::Player {
            sender: uuid::Uuid::nil(),
            signature: Some(Box::new([signature; 256])),
            message: "hi".into(),
            unsigned_content: None,
            fully_filtered: false,
            bound: BoundChatType {
                chat_type: 0,
                sender_name: Component::text("Steve"),
                target_name: None,
            },
        }
    }

    #[test]
    fn only_player_messages_wait_for_the_delay() {
        let (font, lang) = (font(), Lang::empty());
        let mut chat = Chat::new(ChatTypes::default(), None, None);
        let settings = ChatSettings {
            delay: 2.0,
            ..ChatSettings::default()
        };
        chat.set_settings(&settings, &font);
        let system = ChatEvent::System {
            content: Component::text("done"),
            overlay: false,
        };
        chat.receive(system, &lang, &font);
        assert_eq!((chat.messages.len(), chat.queue_size()), (1, 0));
        chat.receive(player(1), &lang, &font);
        assert_eq!((chat.messages.len(), chat.queue_size()), (1, 1));
        chat.clear_messages();
        assert_eq!((chat.messages.len(), chat.queue_size()), (0, 0));
    }

    #[test]
    fn a_young_message_is_deleted_after_sixty_ticks() {
        let (font, lang) = (font(), Lang::empty());
        let mut chat = Chat::new(ChatTypes::default(), None, None);
        chat.receive(player(7), &lang, &font);
        chat.receive(ChatEvent::Delete(Box::new([7; 256])), &lang, &font);
        assert!(chat.messages[0].signature.is_some(), "too young to delete");
        for _ in 0..DELETE_AFTER {
            chat.tick(&font, false);
        }
        let marker = &chat.messages[0];
        assert!(marker.signature.is_none());
        assert_eq!(marker.source, Source::SystemServer);
        assert_eq!(marker.tag.as_ref().map(|t| t.text), Some("chat.tag.system"));
    }

    #[test]
    fn a_wrapped_line_starts_with_a_space() {
        let font = font();
        let mut chat = Chat::new(ChatTypes::default(), None, None);
        chat.add_client_message(StyledText::plain("one\ntwo"), &font);
        let lines: Vec<String> = chat.lines.iter().map(|l| l.content.to_plain()).collect();
        assert_eq!(lines, ["two", "one"], "a newline is no wrap");
    }

    #[test]
    fn chat_colors_off_strips_the_codes() {
        let (font, lang) = (font(), Lang::empty());
        let mut chat = Chat::new(ChatTypes::default(), None, None);
        let system = ChatEvent::System {
            content: Component::text("§cred"),
            overlay: false,
        };
        chat.receive(system, &lang, &font);
        assert!(chat.lines[0].content.spans[0].style.color.is_some());
        let mut settings = ChatSettings::default();
        settings.toggles.set(ChatToggle::Colors, false);
        chat.set_settings(&settings, &font);
        let line = &chat.lines[0].content;
        assert_eq!(
            (line.to_plain().as_str(), line.spans[0].style.color),
            ("red", None)
        );
    }
}
