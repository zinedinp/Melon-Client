//! Chat packets and client lines into messages (`ChatListener`, `ChatComponent.add*Message`).

use super::log::{Logged, Trust};
use super::message::{Ack, Text};
use super::{Chat, Delayed, Sender, Source, Tag};
use crate::text::StyledText;
use crate::text::font::Font;
use melon_assets::i18n::Lang;
use melon_net::play::chat::secure::{Received, VerifiedChat};
use melon_net::play::chat::{BoundChatType, ChatEvent, CompletionAction, FilterMask};
use melon_protocol::component::{Component, Contents, Style, TextColor};
use melon_protocol::signing::now_millis;
use melon_settings::options::ChatToggle;

impl Chat {
    /// A chat packet from the server. Player messages and deletions go through
    /// `SecureChat` first, to [`Self::receive_player`] and [`Self::delete`].
    pub fn receive(&mut self, event: ChatEvent, lang: &Lang, font: &Font) -> Option<StyledText> {
        match event {
            ChatEvent::System { content, overlay } => {
                if overlay {
                    return Some(StyledText::from_component(&content, lang));
                }
                // `handleSystemMessage` → `addServerSystemMessage`: never delayed.
                let shown = self.show(
                    Text::from_component(&content, lang),
                    None,
                    Source::SystemServer,
                    Some(Tag::system_single_player()),
                    font,
                );
                if shown {
                    self.log.push(Logged::System {
                        message: content,
                        time_millis: now_millis(),
                    });
                }
            }
            ChatEvent::ActionBar(content) => {
                return Some(StyledText::from_component(&content, lang));
            }
            ChatEvent::Disguised { message, bound } => {
                let content = self.decorate(&bound, &message, lang);
                let logged = Logged::System {
                    message: self.decorate_component(&bound, &message),
                    time_millis: now_millis(),
                };
                let mut delayed = Delayed::plain(content, Source::Player, Some(Tag::system()));
                delayed.logged = Some(logged);
                self.queue(delayed, font);
            }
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
            // Player messages and deletions come through `receive_player` and `delete`.
            ChatEvent::Player(_)
            | ChatEvent::Delete(_)
            | ChatEvent::Suggestions(_)
            | ChatEvent::Title(_)
            | ChatEvent::Subtitle(_)
            | ChatEvent::TitleTimes { .. }
            | ChatEvent::ClearTitles { .. } => {}
        }
        None
    }

    /// `ChatListener.handlePlayerChatMessage` and `handleChatMessageError`.
    pub fn receive_player(&mut self, received: Received, sender: Sender, lang: &Lang, font: &Font) {
        let delayed = match received {
            Received::Error {
                signature, bound, ..
            } => {
                // `CHAT_VALIDATION_ERROR`.
                let error = Component::translatable("chat.validation_error", Vec::new())
                    .with_style(Style {
                        color: Some(TextColor::RED),
                        italic: Some(true),
                        ..Default::default()
                    });
                Delayed {
                    content: (!sender.blocked).then(|| self.decorate(&bound, &error, lang)),
                    signature: None,
                    source: Source::Player,
                    tag: Some(Tag::error()),
                    ack: signature.map_or(Ack::None, Ack::Hidden),
                    logged: None,
                }
            }
            Received::Message(message) => self.verified(message, sender, lang),
        };
        self.queue(delayed, font);
    }

    /// `handlePlayerChatMessage` up to `showMessageToPlayer`, decided now.
    pub(super) fn verified(
        &self,
        message: Box<VerifiedChat>,
        sender: Sender,
        lang: &Lang,
    ) -> Delayed {
        let only_secure = self.settings.toggles.on(ChatToggle::OnlyShowSecureChat);
        // `decoratedContent`, without the unsigned part for only secure chat.
        let body = match &message.unsigned_content {
            Some(content) if !only_secure => content.clone(),
            _ => Component::text(message.body.content.clone()),
        };
        let decorated = self.decorate(&message.bound, &body, lang);
        let trust = if self.local_player == Some(message.sender()) {
            Trust::Secure
        } else {
            Trust::evaluate(&message, &decorated.colored.to_plain())
        };
        let shown = (!only_secure || trust != Trust::NotSecure)
            && !sender.blocked
            && message.filter != FilterMask::FullyFiltered;
        let content = if message.filter.is_empty() {
            Some(decorated)
        } else {
            message
                .filter
                .apply_with_formatting(&message.body.content)
                .map(|filtered| self.decorate(&message.bound, &filtered, lang))
        };
        Delayed {
            content: content.filter(|_| shown),
            signature: message.signature.clone(),
            source: Source::Player,
            tag: trust.tag(&message.body.content),
            ack: message.signature.clone().map_or(Ack::None, Ack::IfShown),
            logged: Some(Logged::Player {
                name: sender.name.to_owned(),
                message,
                trust,
            }),
        }
    }

    /// `ChatType.Bound.decorate`.
    pub(super) fn decorate(&self, bound: &BoundChatType, content: &Component, lang: &Lang) -> Text {
        Text::from_component(&self.decorate_component(bound, content), lang)
    }

    /// `ChatType.Bound.decorate` as a component.
    pub(super) fn decorate_component(
        &self,
        bound: &BoundChatType,
        content: &Component,
    ) -> Component {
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
        Component::new(Contents::Translatable {
            key: decoration.translation_key.clone(),
            fallback: None,
            args,
        })
        .with_style(decoration.style.clone().unwrap_or_default())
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
}
