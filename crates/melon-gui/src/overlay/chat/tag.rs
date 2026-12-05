//! `GuiMessageTag`: the bar, icon and tooltip a message carries.

use crate::text::{StyledText, TextStyle, colors};
use melon_assets::i18n::Lang;

/// `GuiMessageTag`'s indicator colours.
const SYSTEM_INDICATOR: [f32; 3] = [208.0 / 255.0; 3];
/// `GuiMessageTag.CHAT_ERROR`'s indicator.
const ERROR_INDICATOR: [f32; 3] = [1.0, 85.0 / 255.0, 85.0 / 255.0];

/// `GuiMessageTag.text`: the tooltip.
#[derive(Clone, Debug, PartialEq)]
pub enum TagText {
    /// A translation key.
    Key(&'static str),
    /// `chatModified`: `chat.tag.modified` over the signed original in gray.
    Modified(String),
}

/// `GuiMessageTag.Icon`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagIcon {
    /// `icon/chat_modified`, 9 by 9.
    ChatModified,
}

impl TagIcon {
    /// `width` and `height`.
    pub const SIZE: f32 = 9.0;
}

/// `GuiMessageTag`: the bar left of a message, its icon and its tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub indicator: [f32; 3],
    pub text: TagText,
    pub icon: Option<TagIcon>,
    /// `logTag`.
    pub(super) log: &'static str,
}

impl Tag {
    pub(super) fn keyed(indicator: [f32; 3], key: &'static str, log: &'static str) -> Self {
        Self {
            indicator,
            text: TagText::Key(key),
            icon: None,
            log,
        }
    }

    /// `GuiMessageTag.system`.
    pub(super) fn system() -> Self {
        Self::keyed(SYSTEM_INDICATOR, "chat.tag.system", "System")
    }

    /// `GuiMessageTag.systemSinglePlayer`.
    pub(super) fn system_single_player() -> Self {
        Self::keyed(SYSTEM_INDICATOR, "chat.tag.system_single_player", "System")
    }

    /// `GuiMessageTag.chatNotSecure`.
    pub(super) fn not_secure() -> Self {
        Self::keyed(SYSTEM_INDICATOR, "chat.tag.not_secure", "Not Secure")
    }

    /// `GuiMessageTag.chatError`.
    pub(super) fn error() -> Self {
        Self::keyed(ERROR_INDICATOR, "chat.tag.error", "Chat Error")
    }

    /// The tooltip's text, before `font.split(text, 210)`.
    #[must_use]
    pub fn tooltip(&self, lang: &Lang) -> StyledText {
        match &self.text {
            TagText::Key(key) => StyledText::plain(lang.get_dynamic(key)),
            TagText::Modified(original) => {
                let mut text = StyledText::plain(lang.get("chat.tag.modified"));
                text.push("\n", &TextStyle::default());
                text.push(original, &TextStyle::colored(colors::GRAY));
                text
            }
        }
    }
}
