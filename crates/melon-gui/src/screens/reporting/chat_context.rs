//! `ChatReportContextBuilder`: which messages around a reported one go along as context.

use std::collections::BTreeSet;

use melon_net::play::chat::secure::VerifiedChat;
use melon_protocol::signing::MessageSignature;

use super::log::LogView;
use crate::overlay::chat::log::Logged;

/// `PlayerChatMessage.equals`: the record's fields, without the chat type it was bound to.
pub(crate) fn same_message(a: &VerifiedChat, b: &VerifiedChat) -> bool {
    a.link == b.link
        && a.signature == b.signature
        && a.body == b.body
        && a.unsigned_content == b.unsigned_content
        && a.filter == b.filter
}

/// `ChatReportContextBuilder.Collector`: one tracked message's context.
struct Collector {
    /// `lastSeenSignatures`: the messages the tracked one saw, not yet met.
    last_seen: Vec<MessageSignature>,
    /// `lastChainMessage`: the oldest message of the sender's chain met so far.
    last_chain: Box<VerifiedChat>,
    /// `collectingChain`.
    collecting_chain: bool,
    count: usize,
}

impl Collector {
    fn new(from: &VerifiedChat) -> Self {
        Self {
            last_seen: from.body.last_seen.clone(),
            last_chain: Box::new(from.clone()),
            collecting_chain: true,
            count: 0,
        }
    }

    /// `accept`.
    fn accept(&mut self, message: &VerifiedChat) -> bool {
        if same_message(message, &self.last_chain) {
            return false;
        }
        let mut selected = false;
        if let Some(signature) = &message.signature
            && let Some(i) = self.last_seen.iter().position(|seen| seen == signature)
        {
            self.last_seen.swap_remove(i);
            selected = true;
        }
        if self.collecting_chain && self.last_chain.sender() == message.sender() {
            if self.last_chain.link.is_descendant_of(&message.link) {
                selected = true;
                *self.last_chain = message.clone();
            } else {
                self.collecting_chain = false;
            }
        }
        if selected {
            self.count += 1;
        }
        selected
    }

    /// `isComplete`.
    fn is_complete(&self, leading: usize) -> bool {
        self.count >= leading || (!self.collecting_chain && self.last_seen.is_empty())
    }
}

/// `ChatReportContextBuilder`.
pub(crate) struct ChatReportContextBuilder {
    /// `leadingCount`.
    leading: usize,
    active: Vec<Collector>,
}

impl ChatReportContextBuilder {
    pub(crate) fn new(leading: usize) -> Self {
        Self {
            leading,
            active: Vec::new(),
        }
    }

    /// `collectAllContext`: from the newest root down, every root and its context.
    pub(crate) fn collect_all_context(
        &mut self,
        log: &impl LogView,
        roots: &BTreeSet<usize>,
        mut handler: impl FnMut(usize, &Logged),
    ) {
        let mut uncollected = roots.clone();
        let Some(&last) = uncollected.last() else {
            return;
        };
        let mut id = last;
        while id >= log.start() && (self.is_active() || !uncollected.is_empty()) {
            if let Some(logged @ Logged::Player { message, .. }) = log.lookup(id) {
                let context = self.accept_context(message);
                if uncollected.remove(&id) {
                    self.track_context(message);
                    handler(id, logged);
                } else if context {
                    handler(id, logged);
                }
            }
            let Some(next) = id.checked_sub(1) else {
                break;
            };
            id = next;
        }
    }

    /// `trackContext`.
    pub(crate) fn track_context(&mut self, message: &VerifiedChat) {
        self.active.push(Collector::new(message));
    }

    /// `acceptContext`: whether any tracked message wants this one.
    pub(crate) fn accept_context(&mut self, message: &VerifiedChat) -> bool {
        let leading = self.leading;
        let mut collected = false;
        self.active.retain_mut(|collector| {
            if collector.accept(message) {
                collected = true;
                !collector.is_complete(leading)
            } else {
                true
            }
        });
        collected
    }

    /// `isActive`.
    pub(crate) fn is_active(&self) -> bool {
        !self.active.is_empty()
    }
}
