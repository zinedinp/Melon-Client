//! What the chat holds: messages, their wrapped lines and what waits to be shown.

use super::log::Logged;
use super::{Source, Tag};
use crate::text::StyledText;
use melon_assets::i18n::Lang;
use melon_protocol::component::Component;
use melon_protocol::signing::MessageSignature;

/// `markMessageAsProcessed` once a message is accepted.
#[derive(Clone, Debug)]
pub(super) enum Ack {
    None,
    /// `handlePlayerChatMessage`: acknowledged as seen when shown.
    IfShown(MessageSignature),
    /// `handleChatMessageError`: never counted as seen.
    Hidden(MessageSignature),
}

/// The sender of a player message, as the player list and the social manager know them.
#[derive(Clone, Copy, Debug)]
pub struct Sender<'a> {
    /// The profile name, for the chat log.
    pub name: &'a str,
    /// `Minecraft.isBlocked` or `isFriendOnlyRestricted`.
    pub blocked: bool,
}

/// A message's text, and the same without its `§` codes for chat colours off.
#[derive(Clone, Debug)]
pub(super) struct Text {
    pub(super) colored: StyledText,
    /// `None` when stripping changes nothing.
    pub(super) stripped: Option<StyledText>,
}

impl Text {
    pub(super) fn from_component(component: &Component, lang: &Lang) -> Self {
        let colored = StyledText::from_component(component, lang);
        let stripped = StyledText::from_component_stripped(component, lang);
        Self {
            stripped: (stripped != colored).then_some(stripped),
            colored,
        }
    }

    /// Text that has no `§` codes left to strip.
    pub(super) fn styled(colored: StyledText) -> Self {
        Self {
            colored,
            stripped: None,
        }
    }

    /// `ComponentRenderUtils.stripColor`.
    pub(super) fn shown(&self, colors: bool) -> &StyledText {
        match &self.stripped {
            Some(stripped) if !colors => stripped,
            _ => &self.colored,
        }
    }
}

/// `GuiMessage`.
#[derive(Clone, Debug)]
pub(super) struct Message {
    pub(super) added: u32,
    pub(super) content: Text,
    pub(super) signature: Option<MessageSignature>,
    pub(super) source: Source,
    pub(super) tag: Option<Tag>,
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
pub(super) struct Deletion {
    pub(super) signature: MessageSignature,
    pub(super) after: u32,
    pub(super) marker: String,
}

/// A message held back by the chat delay (`ChatListener.Message`).
pub(super) struct Delayed {
    /// `None` when it won't show (blocked, filtered, or not secure enough).
    pub(super) content: Option<Text>,
    /// What a deletion finds it by, and the shown message keeps.
    pub(super) signature: Option<MessageSignature>,
    pub(super) source: Source,
    pub(super) tag: Option<Tag>,
    pub(super) ack: Ack,
    /// What goes into the chat log once shown.
    pub(super) logged: Option<Logged>,
}

impl Delayed {
    /// A message without a signature or a log entry.
    pub(super) fn plain(content: Text, source: Source, tag: Option<Tag>) -> Self {
        Self {
            content: Some(content),
            signature: None,
            source,
            tag,
            ack: Ack::None,
            logged: None,
        }
    }
}
