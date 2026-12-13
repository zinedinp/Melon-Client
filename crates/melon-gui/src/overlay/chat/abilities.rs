//! `ChatAbilities` and `ChatRestriction`: what the chat lets this player do,
//! and the chat screen's `ChatComponent.DisplayMode` prompt about it.

use crate::text::font::Font;
use crate::text::{Format, Hover, StyledText, TextStyle, colors};
use melon_assets::i18n::Lang;
use melon_protocol::component::ClickEvent;
use melon_settings::options::ChatVisibility;
use std::sync::Arc;

/// `ComponentRenderUtils.clipText`'s ellipsis.
const ELLIPSIS: &str = "...";

/// `ChatComponent.GO_TO_RESTRICTIONS_SCREEN`: the prompt's click.
pub const GO_TO_RESTRICTIONS_SCREEN: &str = "minecraft:internal/go_to_restrictions_screen";

/// `ChatRestriction`, those Melon has: the chat visibility option's. The
/// launcher's (`DISABLED_BY_LAUNCHER`) and the profile's (`DISABLED_BY_PROFILE`)
/// have no source in Melon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRestriction {
    /// `CHAT_AND_COMMANDS_DISABLED_BY_OPTIONS`: Chat Hidden.
    ChatAndCommandsDisabledByOptions,
    /// `CHAT_DISABLED_BY_OPTIONS`: Commands Only.
    ChatDisabledByOptions,
}

impl ChatRestriction {
    /// `display`.
    #[must_use]
    pub const fn display_key(self) -> &'static str {
        match self {
            Self::ChatAndCommandsDisabledByOptions => {
                "chat_restriction.chat_and_commands_disabled_by_options"
            }
            Self::ChatDisabledByOptions => "chat_restriction.chat_disabled_by_options",
        }
    }

    /// `action`'s title: both go to the chat settings (`GO_TO_CHAT_SETTINGS`).
    #[must_use]
    pub const fn action_key(self) -> &'static str {
        "chat_restriction.chat_disabled_by_options.action"
    }
}

/// `ChatAbilities`, with `Minecraft.allowChatOnlyWithFriend` read beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatAbilities {
    restriction: Option<ChatRestriction>,
    /// `allowChatOnlyWithFriend`: the account sees only its friends' chat.
    friends_only: bool,
}

impl ChatAbilities {
    /// `Minecraft.computeChatAbilities` for the visibility option, and whether
    /// the account chats with friends only.
    #[must_use]
    pub const fn new(visibility: ChatVisibility, friends_only: bool) -> Self {
        let restriction = match visibility {
            ChatVisibility::Full => None,
            ChatVisibility::System => Some(ChatRestriction::ChatDisabledByOptions),
            ChatVisibility::Hidden => Some(ChatRestriction::ChatAndCommandsDisabledByOptions),
        };
        Self {
            restriction,
            friends_only,
        }
    }

    /// [`Self::new`] with the friends service's answer, as vanilla asks
    /// `Minecraft.allowChatOnlyWithFriend` when a screen opens.
    #[must_use]
    pub fn current(visibility: ChatVisibility) -> Self {
        Self::new(
            visibility,
            melon_net::friends::allow_chat_only_with_friend(),
        )
    }

    /// `restrictions`.
    pub fn restrictions(&self) -> impl Iterator<Item = ChatRestriction> {
        self.restriction.into_iter()
    }

    /// `hasAnyRestrictions`.
    #[must_use]
    pub const fn has_any_restrictions(&self) -> bool {
        self.restriction.is_some()
    }

    #[must_use]
    pub const fn friends_only(&self) -> bool {
        self.friends_only
    }

    /// `canSendMessages`.
    #[must_use]
    pub const fn can_send_messages(&self) -> bool {
        self.restriction.is_none()
    }

    /// `canSendCommands`.
    #[must_use]
    pub const fn can_send_commands(&self) -> bool {
        !matches!(
            self.restriction,
            Some(ChatRestriction::ChatAndCommandsDisabledByOptions)
        )
    }

    /// `canReceivePlayerMessages`.
    #[must_use]
    pub const fn can_receive_player_messages(&self) -> bool {
        self.can_send_messages()
    }

    /// `canReceiveSystemMessages`.
    #[must_use]
    pub const fn can_receive_system_messages(&self) -> bool {
        self.can_send_commands()
    }

    /// `ChatScreen.init`'s display mode: `FOREGROUND_RESTRICTED` before
    /// `FOREGROUND_RESTRICTED_FRIENDS_ONLY`, else none.
    #[must_use]
    pub const fn prompt(&self) -> Option<RestrictedPrompt> {
        if self.has_any_restrictions() {
            Some(RestrictedPrompt::Restricted)
        } else if self.friends_only {
            Some(RestrictedPrompt::FriendsOnly)
        } else {
            None
        }
    }
}

/// `ChatComponent.RestrictedPrompt`: the line above the open chat's messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestrictedPrompt {
    /// `FOREGROUND_RESTRICTED`.
    Restricted,
    /// `FOREGROUND_RESTRICTED_FRIENDS_ONLY` (26.4).
    FriendsOnly,
}

impl RestrictedPrompt {
    const fn key(self) -> &'static str {
        match self {
            Self::Restricted => "chat_screen.restricted",
            Self::FriendsOnly => "chat_screen.restricted_friends_only",
        }
    }

    /// `message`: red, underlined, opening the Restrictions screen; with
    /// `hover` the whole message as its tooltip (`messageWithHover`), for a
    /// line clipped to the chat's width.
    fn message(self, lang: &Lang, text: &str, hover: bool) -> StyledText {
        let mut style = TextStyle {
            color: Some(colors::RED),
            click: Some(Arc::new(ClickEvent::Custom {
                id: GO_TO_RESTRICTIONS_SCREEN.to_owned(),
                payload: None,
            })),
            hover: hover.then(|| Arc::new(Hover::Text(StyledText::plain(lang.get(self.key()))))),
            ..TextStyle::default()
        };
        style.formats.set(Format::Underlined, true);
        let mut message = StyledText::default();
        message.push(text, &style);
        message
    }

    /// The line `extractRenderState` draws in a chat `max_width` wide:
    /// the message, or `ComponentRenderUtils.clipText` of it with its hover.
    #[must_use]
    pub fn line(self, font: &Font, lang: &Lang, max_width: f32) -> StyledText {
        let text = lang.get(self.key());
        if font.text_width(text) <= max_width {
            return self.message(lang, text, false);
        }
        let room = max_width - font.text_width(ELLIPSIS);
        let mut clipped = String::new();
        for c in text.chars() {
            clipped.push(c);
            if font.text_width(&clipped) > room {
                clipped.pop();
                break;
            }
        }
        clipped.push_str(ELLIPSIS);
        self.message(lang, &clipped, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_options_restrict_before_friends_only_prompts() {
        let open = ChatAbilities::new(ChatVisibility::Full, false);
        assert_eq!(open.prompt(), None);
        assert!(open.can_receive_player_messages() && open.can_send_commands());

        let friends = ChatAbilities::new(ChatVisibility::Full, true);
        assert_eq!(friends.prompt(), Some(RestrictedPrompt::FriendsOnly));
        assert!(
            friends.can_receive_player_messages(),
            "friends' chat still comes"
        );

        let commands = ChatAbilities::new(ChatVisibility::System, true);
        assert_eq!(commands.prompt(), Some(RestrictedPrompt::Restricted));
        assert!(!commands.can_send_messages() && commands.can_send_commands());
        assert!(commands.can_receive_system_messages());

        let hidden = ChatAbilities::new(ChatVisibility::Hidden, false);
        assert_eq!(
            hidden.restrictions().collect::<Vec<_>>(),
            [ChatRestriction::ChatAndCommandsDisabledByOptions]
        );
        assert!(!hidden.can_send_commands() && !hidden.can_receive_system_messages());
    }
}
