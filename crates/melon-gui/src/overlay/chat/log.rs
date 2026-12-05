//! What the chat showed, kept for chat reports (`ChatLog`, `LoggedChatMessage`).

use std::collections::VecDeque;

use melon_net::play::chat::secure::VerifiedChat;
use melon_protocol::component::Component;
use melon_protocol::signing::now_millis;

use super::{Tag, TagIcon, TagText};

/// `ReportingContext.LOG_CAPACITY`.
const LOG_CAPACITY: usize = 1024;
/// `PlayerChatMessage.MESSAGE_EXPIRES_AFTER_CLIENT`: seven minutes.
const CLIENT_EXPIRY_MILLIS: i64 = 7 * 60 * 1000;
/// `GuiMessageTag.CHAT_MODIFIED_INDICATOR_COLOR`.
const MODIFIED_INDICATOR: [f32; 3] = [96.0 / 255.0; 3];

/// `ChatTrustLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Secure,
    Modified,
    NotSecure,
}

impl Trust {
    /// `ChatTrustLevel.evaluate`: `shown` is the decorated message's plain text.
    #[must_use]
    pub fn evaluate(message: &VerifiedChat, shown: &str) -> Self {
        let expired = now_millis() > message.body.timestamp_millis + CLIENT_EXPIRY_MILLIS;
        if message.signature.is_none() || expired {
            Self::NotSecure
        } else if !shown.contains(&message.body.content)
            || message
                .unsigned_content
                .as_ref()
                .is_some_and(has_other_font)
        {
            Self::Modified
        } else {
            Self::Secure
        }
    }

    /// `createTag`.
    #[must_use]
    pub fn tag(self, signed_content: &str) -> Option<Tag> {
        match self {
            Self::Secure => None,
            Self::Modified => Some(Tag {
                indicator: MODIFIED_INDICATOR,
                text: TagText::Modified(signed_content.to_owned()),
                icon: Some(TagIcon::ChatModified),
                log: "Modified",
            }),
            Self::NotSecure => Some(Tag::not_secure()),
        }
    }
}

/// `containsModifiedStyle`: a font other than the default anywhere in the tree.
fn has_other_font(component: &Component) -> bool {
    fn visit(component: &Component, inherited: Option<&str>) -> bool {
        let font = component
            .style
            .font
            .as_ref()
            .map(|font| font.0.as_str())
            .or(inherited);
        font.is_some_and(|font| font != "minecraft:default")
            || component.extra.iter().any(|child| visit(child, font))
    }
    visit(component, None)
}

/// `LoggedChatMessage`.
#[derive(Clone, Debug)]
pub enum Logged {
    /// `LoggedChatMessage.Player`, with the sender's profile name.
    Player {
        name: String,
        message: Box<VerifiedChat>,
        trust: Trust,
    },
    /// `LoggedChatMessage.System`.
    System {
        message: Component,
        time_millis: i64,
    },
}

impl Logged {
    /// `canReport`: a signed message from that player.
    #[must_use]
    pub fn can_report(&self, player: uuid::Uuid) -> bool {
        matches!(self, Self::Player { message, .. }
            if message.signature.is_some() && message.sender() == player)
    }
}

/// `ChatLog`: the last 1024 entries, by increasing id.
#[derive(Debug, Default)]
pub struct ChatLog {
    entries: VecDeque<Logged>,
    next_id: usize,
}

impl ChatLog {
    /// `push`.
    pub fn push(&mut self, entry: Logged) {
        if self.entries.len() == LOG_CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
        self.next_id += 1;
    }

    /// `start`: the oldest id still kept.
    #[must_use]
    pub fn start(&self) -> usize {
        self.next_id - self.entries.len()
    }

    /// One past `end`, the newest id.
    #[must_use]
    pub fn next_id(&self) -> usize {
        self.next_id
    }

    /// `lookup`.
    #[must_use]
    pub fn lookup(&self, id: usize) -> Option<&Logged> {
        self.entries.get(id.checked_sub(self.start())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn system(n: i64) -> Logged {
        Logged::System {
            message: Component::empty(),
            time_millis: n,
        }
    }

    #[test]
    fn the_log_keeps_the_newest_1024() {
        let mut log = ChatLog::default();
        for n in 0..1030 {
            log.push(system(n));
        }
        assert_eq!((log.start(), log.next_id()), (6, 1030));
        assert!(log.lookup(5).is_none());
        assert!(matches!(
            log.lookup(6),
            Some(Logged::System { time_millis: 6, .. })
        ));
        assert!(log.lookup(1030).is_none());
    }

    #[test]
    fn another_font_marks_unsigned_content_modified() {
        use melon_protocol::component::{FontDescription, Style};
        let alt = Style {
            font: Some(FontDescription("minecraft:alt".into())),
            ..Style::default()
        };
        let plain = Component::text("a").append(Component::text("b"));
        assert!(!has_other_font(&plain));
        let inherited = Component::text("a")
            .with_style(alt)
            .append(Component::text("b"));
        assert!(has_other_font(&inherited));
    }
}
