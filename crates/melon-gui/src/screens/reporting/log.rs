//! The chat log as the report screens read it, and `ChatSelectionLogFiller`.

use std::collections::VecDeque;

use melon_net::play::chat::secure::VerifiedChat;
use melon_protocol::signing::Link;
use uuid::Uuid;

use super::chat_context::{ChatReportContextBuilder, same_message};
use crate::overlay::chat::log::{ChatLog, Logged};

/// `ChatLog`'s reading side.
pub trait LogView {
    /// `start`: the oldest id kept.
    fn start(&self) -> usize;
    /// One past `end`, the newest id.
    fn next_id(&self) -> usize;
    /// `lookup`.
    fn lookup(&self, id: usize) -> Option<&Logged>;
}

impl LogView for ChatLog {
    fn start(&self) -> usize {
        ChatLog::start(self)
    }

    fn next_id(&self) -> usize {
        ChatLog::next_id(self)
    }

    fn lookup(&self, id: usize) -> Option<&Logged> {
        ChatLog::lookup(self, id)
    }
}

/// `ReportingContext.LOG_CAPACITY`.
const LOG_CAPACITY: usize = 1024;

/// `ReportingContext.chatLog`: the reporting context's own log, fed from each world's chat
/// log in turn, so it outlives a connection as vanilla's does.
#[derive(Clone, Debug, Default)]
pub struct LogSnapshot {
    entries: VecDeque<Logged>,
    next_id: usize,
    /// The id in the world's log up to which it was copied.
    copied: usize,
}

impl LogSnapshot {
    /// A new world's log follows: its ids start over.
    pub fn attach(&mut self) {
        self.copied = 0;
    }

    /// Copies what the world's `log` gained since the last call.
    pub fn sync(&mut self, log: &impl LogView) {
        if log.next_id() < self.copied {
            // Another log, not announced by `attach`.
            self.copied = 0;
        }
        for id in self.copied.max(log.start())..log.next_id() {
            if let Some(entry) = log.lookup(id) {
                if self.entries.len() == LOG_CAPACITY {
                    self.entries.pop_front();
                }
                self.entries.push_back(entry.clone());
                self.next_id += 1;
            }
        }
        self.copied = log.next_id();
    }
}

impl LogView for LogSnapshot {
    fn start(&self) -> usize {
        self.next_id - self.entries.len()
    }

    fn next_id(&self) -> usize {
        self.next_id
    }

    fn lookup(&self, id: usize) -> Option<&Logged> {
        self.entries.get(id.checked_sub(self.start())?)
    }
}

/// What `ChatSelectionLogFiller.fillNextPage` hands out, newest first.
#[derive(Clone, Debug, PartialEq)]
pub enum Filled {
    /// `acceptMessage`: a message by its log id.
    Message(usize),
    /// `gui.chatSelection.fold`: this many messages left out.
    Folded(usize),
    /// `gui.chatSelection.join`: the reported player's chain started anew, by this name.
    Joined(String),
}

/// `ChatSelectionLogFiller`: the log a page at a time, newest first, reported player's
/// messages and their context, folding the rest.
pub struct LogFiller {
    /// The reported player: their signed messages can be picked.
    reported: Uuid,
    context: ChatReportContextBuilder,
    /// `previousLink`.
    previous_link: Option<Link>,
    /// One past the next id to look at (`eventId + 1`).
    next: usize,
    /// `missedCount`.
    missed: usize,
    /// `lastMessage`: a message logged twice in a row is shown once.
    last_message: Option<Box<VerifiedChat>>,
}

impl LogFiller {
    /// `new ChatSelectionLogFiller(context, message -> message.canReport(reported))`.
    pub fn new(log: &impl LogView, reported: Uuid, leading_context: usize) -> Self {
        Self {
            reported,
            context: ChatReportContextBuilder::new(leading_context),
            previous_link: None,
            next: log.next_id(),
            missed: 0,
            last_message: None,
        }
    }

    /// `fillNextPage`: up to `page_size` messages more.
    pub fn fill_next_page(&mut self, log: &impl LogView, page_size: usize, out: &mut Vec<Filled>) {
        let mut count = 0;
        while count < page_size {
            let Some(id) = self.next.checked_sub(1) else {
                break;
            };
            let Some(logged) = log.lookup(id) else {
                break;
            };
            self.next = id;
            let Logged::Player { name, message, .. } = logged else {
                continue;
            };
            if self
                .last_message
                .as_deref()
                .is_some_and(|last| same_message(last, message))
            {
                continue;
            }
            if self.accept(logged, name, message, out) {
                if self.missed > 0 {
                    out.push(Filled::Folded(self.missed));
                    self.missed = 0;
                }
                out.push(Filled::Message(id));
                count += 1;
            } else {
                self.missed += 1;
            }
            self.last_message = Some(message.clone());
        }
    }

    /// `acceptMessage`.
    fn accept(
        &mut self,
        logged: &Logged,
        name: &str,
        message: &VerifiedChat,
        out: &mut Vec<Filled>,
    ) -> bool {
        let context = self.context.accept_context(message);
        if !logged.can_report(self.reported) {
            return context;
        }
        self.context.track_context(message);
        if self
            .previous_link
            .is_some_and(|previous| !previous.is_descendant_of(&message.link))
        {
            out.push(Filled::Joined(name.to_owned()));
        }
        self.previous_link = Some(message.link);
        true
    }
}
