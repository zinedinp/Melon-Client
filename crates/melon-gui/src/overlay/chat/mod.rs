//! Vanilla's chat on the client.

pub mod abilities;
mod delay;
mod delete;
mod draw;
pub mod history;
pub mod input;
mod layout;
mod lines;
pub mod log;
mod message;
mod receive;
pub mod sprites;
mod tag;
#[cfg(test)]
mod tests;

use message::{Delayed, Deletion, Message};
pub use message::{Line, Sender};
pub use tag::{Tag, TagIcon, TagText};

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;

use crate::text::font::Font;
use history::CommandHistory;
use log::ChatLog;
use melon_net::play::chat::ChatTypes;
use melon_protocol::signing::MessageSignature;
use melon_settings::options::{ChatSettings, ChatToggle};
use miraculix::cast::Cast;

/// `ChatComponent.MAX_CHAT_HISTORY`.
const MAX_MESSAGES: usize = 100;
/// `ChatComponent.BOTTOM_MARGIN`.
const BOTTOM_MARGIN: f32 = 40.0;

/// `GuiMessageSource`: what the chat visibility option filters on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Player,
    SystemServer,
    SystemClient,
}

/// `ChatComponent.deleteMessageOrDelay`: a message can be deleted this many ticks after it came.
const DELETE_AFTER: u32 = 60;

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
    /// `markMessageAsProcessed` calls for the connection: signature and whether shown.
    processed: Vec<(MessageSignature, bool)>,
    /// `ReportingContext.chatLog`.
    pub log: ChatLog,
    /// `ClientSuggestionProvider.customCompletionSuggestions`.
    custom_completions: HashSet<String>,
    /// `Hud.getGuiTicks`.
    ticks: u32,
    types: ChatTypes,
    /// This player on its own integrated server, whose messages are trusted
    /// (`ChatListener.isSenderLocalPlayer`).
    local_player: Option<uuid::Uuid>,
    /// Melon's signing lock in the input, `None` on the integrated server.
    lock: Option<sprites::Lock>,
    settings: ChatSettings,
    /// `ChatScreen.displayMode`'s prompt line, while the chat screen is open.
    prompt: Option<crate::text::StyledText>,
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
            processed: Vec::new(),
            log: ChatLog::default(),
            custom_completions: HashSet::new(),
            ticks: 0,
            types,
            local_player,
            lock: None,
            settings: ChatSettings::default(),
            prompt: None,
        }
    }

    /// `ChatScreen.displayMode`: the restricted prompt the open chat shows, or none.
    pub fn set_prompt(
        &mut self,
        prompt: Option<abilities::RestrictedPrompt>,
        font: &Font,
        lang: &melon_assets::i18n::Lang,
    ) {
        let scale = self.scale();
        self.prompt = prompt
            .filter(|_| scale > 0.0)
            .map(|prompt| prompt.line(font, lang, (self.width() / scale).ceil()));
    }

    /// Shows the signing lock in the input, or hides it with `None`.
    pub fn set_lock(&mut self, lock: Option<sprites::Lock>) {
        self.lock = lock;
    }

    #[must_use]
    pub(crate) fn lock(&self) -> Option<sprites::Lock> {
        self.lock
    }

    /// The `hideMatchedNames` option.
    #[must_use]
    pub fn hides_matched_names(&self) -> bool {
        self.settings.toggles.on(ChatToggle::HideMatchedNames)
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

    /// `ChatComponent.clearMessages(false)` (F3+D).
    pub fn clear_messages(&mut self) {
        // `flushQueue` shows the delayed messages, which the clear then drops.
        self.delayed.clear();
        self.previous_message_ms = 0;
        self.deletions.clear();
        self.messages.clear();
        self.lines.clear();
    }

    /// The server's words for Tab outside commands.
    pub(crate) fn custom_completions(&self) -> impl Iterator<Item = &String> {
        self.custom_completions.iter()
    }

    /// `addRecentChat`.
    pub(crate) fn add_recent(&mut self, message: &str) {
        self.history.add(message);
    }
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}
