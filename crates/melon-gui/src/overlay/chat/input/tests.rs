use super::*;
use crate::overlay::chat::abilities::ChatAbilities;
use crate::overlay::command_line::tests::with_completer;
use melon_settings::options::ChatVisibility;

fn tab(screen: &mut ChatInput, chat: &mut Chat, completer: &Completer) {
    let settings = ChatSettings::default();
    screen.on_text(&TextEvent::Tab { shift: false }, chat, &settings, completer);
}

#[test]
fn messages_are_normalized() {
    assert_eq!(normalize("  hallo   welt  "), "hallo welt");
    assert_eq!(normalize(&"x".repeat(300)).len(), 256);
    assert_eq!(normalize("a\u{a0}\u{a0}b"), "a  b");
    assert_eq!(normalize(&"\u{1f600}".repeat(200)).chars().count(), 128);
}

#[test]
fn tab_opens_the_list_then_takes_and_cycles() {
    with_completer(|completer| {
        let mut chat = Chat::new(melon_net::play::chat::ChatTypes::default(), None, None);
        let mut screen = ChatInput::new("/gamemode ", false, 0);
        tab(&mut screen, &mut chat, completer);
        assert_eq!(
            screen.value(),
            "/gamemode ",
            "the first Tab only opens the list"
        );
        tab(&mut screen, &mut chat, completer);
        assert_eq!(screen.value(), "/gamemode creative");
        tab(&mut screen, &mut chat, completer);
        assert_eq!(screen.value(), "/gamemode survival");

        let mut screen = ChatInput::new("/GI", false, 0);
        tab(&mut screen, &mut chat, completer);
        tab(&mut screen, &mut chat, completer);
        assert_eq!(screen.value(), "/give");
        let mut screen = ChatInput::new("/give", false, 0);
        tab(&mut screen, &mut chat, completer);
        assert!(
            !screen.line.is_completing(),
            "what is typed is no suggestion"
        );

        let mut screen = ChatInput::new("hi st", false, 0);
        tab(&mut screen, &mut chat, completer);
        tab(&mut screen, &mut chat, completer);
        assert_eq!(screen.value(), "hi Steve");
        let mut screen = ChatInput::new("hi mel", false, 0);
        tab(&mut screen, &mut chat, completer);
        tab(&mut screen, &mut chat, completer);
        assert_eq!(screen.value(), "hi melon", "the server's custom words");
        let mut screen = ChatInput::new("", false, 0);
        tab(&mut screen, &mut chat, completer);
        assert!(
            !screen.line.is_completing(),
            "a blank line suggests nothing"
        );
    });
}

#[test]
fn history_and_suggestions_end_a_draft() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut chat = Chat::new(melon_net::play::chat::ChatTypes::default(), None, None);
        chat.add_recent("/give");
        let mut screen = ChatInput::new("hello", true, chat.history.len());
        assert_eq!(
            screen.draft().as_deref(),
            Some("hello"),
            "an untouched draft stays"
        );
        screen.on_text(&TextEvent::Up, &mut chat, &settings, completer);
        assert_eq!(screen.value(), "/give");
        assert!(!screen.is_draft);
    });
}

#[test]
fn the_navigation_leaves_the_chat_its_keys() {
    use crate::overlay::Overlay;
    assert!(ChatInput::new("hi", false, 0).typing());
}

#[test]
fn restricted_input_stays() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut chat = Chat::new(melon_net::play::chat::ChatTypes::default(), None, None);
        let mut sends = |text: &str| {
            let mut screen = ChatInput::new(text, false, 0);
            screen.line.abilities = ChatAbilities::new(ChatVisibility::System, false);
            screen.edited(&settings, completer);
            let action = screen.on_text(&TextEvent::Enter, &mut chat, &settings, completer);
            matches!(action, OverlayAction::Send { .. })
        };
        assert!(sends("/give 3"));
        assert!(sends(""));
        assert!(!sends("hello"));
    });
}

#[test]
fn the_chat_in_bed_stays_open_and_empty_after_sending() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut chat = Chat::new(melon_net::play::chat::ChatTypes::default(), None, None);
        let mut screen = ChatInput::in_bed("good night", false, 0);
        let action = screen.on_text(&TextEvent::Enter, &mut chat, &settings, completer);
        let OverlayAction::Sequence(actions) = action else {
            panic!("expected the message and the cleared input's update");
        };
        assert!(matches!(
            &actions[0],
            OverlayAction::Send { message, close: false } if message == "good night"
        ));
        assert_eq!(screen.value(), "");
    });
}
