use super::*;
use crate::text::StyledText;
use melon_assets::i18n::Lang;
use melon_net::play::chat::secure::{Received, VerifiedChat};
use melon_net::play::chat::{BoundChatType, ChatEvent};
use melon_protocol::component::Component;
use melon_protocol::signing::now_millis;

fn font() -> Font {
    Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new())
}

const STEVE: Sender = Sender {
    name: "Steve",
    blocked: false,
};

fn verified(signature: u8, content: &str) -> VerifiedChat {
    VerifiedChat {
        link: melon_protocol::signing::Link::root(uuid::Uuid::nil(), uuid::Uuid::nil()),
        signature: Some(Box::new([signature; 256])),
        body: melon_protocol::signing::Body {
            content: content.into(),
            timestamp_millis: now_millis(),
            salt: 0,
            last_seen: Vec::new(),
        },
        unsigned_content: None,
        filter: melon_net::play::chat::FilterMask::PassThrough,
        bound: BoundChatType {
            chat_type: 0,
            sender_name: Component::text("Steve"),
            target_name: None,
        },
    }
}

fn player(signature: u8) -> Received {
    Received::Message(Box::new(verified(signature, "hi")))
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
    chat.receive_player(player(1), STEVE, &lang, &font);
    assert_eq!((chat.messages.len(), chat.queue_size()), (1, 1));
    assert!(chat.take_processed().is_empty(), "acknowledged once shown");
    chat.clear_messages();
    assert_eq!((chat.messages.len(), chat.queue_size()), (0, 0));
}

#[test]
fn a_young_message_is_deleted_after_sixty_ticks() {
    let (font, lang) = (font(), Lang::empty());
    let mut chat = Chat::new(ChatTypes::default(), None, None);
    chat.receive_player(player(7), STEVE, &lang, &font);
    chat.delete(Box::new([7; 256]), &lang, &font);
    assert!(chat.messages[0].signature.is_some(), "too young to delete");
    for _ in 0..DELETE_AFTER {
        chat.tick(&font, false);
    }
    let marker = &chat.messages[0];
    assert!(marker.signature.is_none());
    assert_eq!(marker.source, Source::SystemServer);
    assert_eq!(
        marker.tag.as_ref().map(|t| &t.text),
        Some(&TagText::Key("chat.tag.system"))
    );
}

#[test]
fn shown_and_hidden_messages_are_acknowledged_accordingly() {
    let (font, lang) = (font(), Lang::empty());
    let mut chat = Chat::new(ChatTypes::default(), None, None);
    chat.receive_player(player(1), STEVE, &lang, &font);
    let blocked = Sender {
        blocked: true,
        ..STEVE
    };
    chat.receive_player(player(2), blocked, &lang, &font);
    let error = Received::Error {
        sender: uuid::Uuid::nil(),
        signature: Some(Box::new([3; 256])),
        bound: verified(0, "").bound,
    };
    chat.receive_player(error, STEVE, &lang, &font);
    let processed: Vec<(u8, bool)> = chat
        .take_processed()
        .into_iter()
        .map(|(signature, shown)| (signature[0], shown))
        .collect();
    assert_eq!(processed, [(1, true), (2, false), (3, false)]);
    assert_eq!(
        chat.messages.len(),
        2,
        "the error shows, the blocked one doesn't"
    );
    assert_eq!(chat.messages[0].tag, Some(Tag::error()));
    assert_eq!((chat.log.start(), chat.log.next_id()), (0, 1));
}

#[test]
fn a_decorated_message_without_its_signed_text_is_modified() {
    let font = font();
    let lang = Lang::from_pairs(&[("chat.type.text", "<%s> %s")]);
    let mut chat = Chat::new(ChatTypes::default(), None, None);
    let mut message = verified(1, "hi");
    message.unsigned_content = Some(Component::text("bye"));
    chat.receive_player(Received::Message(Box::new(message)), STEVE, &lang, &font);
    let tag = chat.messages[0].tag.as_ref().unwrap();
    assert_eq!(tag.text, TagText::Modified("hi".into()));
    assert_eq!(tag.icon, Some(TagIcon::ChatModified));
    chat.receive_player(player(2), STEVE, &lang, &font);
    assert_eq!(chat.messages[0].tag, None, "signed and as sent: secure");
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
