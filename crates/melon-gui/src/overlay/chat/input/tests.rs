use super::*;
use melon_net::play::chat::command_suggestions::Registries;
use melon_net::play::chat::commands::{Argument, Node, NodeKind, Parser};

/// Runs `f` with a command tree of `/gamemode` and `/give <count>` (at least 0),
/// and players Steve and alex.
fn with_completer(f: impl FnOnce(&Completer)) {
    let node = |kind, children: &[usize]| Node {
        kind,
        executable: true,
        restricted: false,
        children: children.to_vec(),
        redirect: None,
    };
    let literal = |name: &str, children: &[usize]| node(NodeKind::Literal(name.into()), children);
    let tree = CommandTree {
        nodes: vec![
            node(NodeKind::Root, &[1, 4]),
            literal("gamemode", &[2, 3]),
            literal("survival", &[]),
            literal("creative", &[]),
            literal("give", &[5]),
            node(
                NodeKind::Argument(Argument {
                    name: "count".into(),
                    parser: Parser::Integer {
                        min: 0,
                        max: i64::from(i32::MAX),
                        long: false,
                    },
                    parser_id: 3,
                    greedy: false,
                    words: 1,
                    suggestions: None,
                }),
                &[],
            ),
        ],
        root: 0,
    };
    let registries = Registries::default();
    let lang = Lang::from_pairs(&[
        (
            "argument.integer.low",
            "Integer must not be less than %s, found %s",
        ),
        ("command.context.parse_error", "%s at position %s: %s"),
        ("command.unknown.command", "Unknown"),
        ("command.unknown.argument", "Incorrect"),
    ]);
    let known = Known {
        players: vec!["Steve".to_owned(), "alex".to_owned()],
        custom: vec!["melon".to_owned()],
        ..Known::default()
    };
    f(&Completer {
        tree: &tree,
        source: Source {
            registries: &registries,
            known: &known,
            selectors: false,
        },
        lang: &lang,
    });
}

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
fn a_suggestion_replaces_its_range() {
    with_completer(|completer| {
        let mut screen = ChatInput::new("/gamemode cr", false, 0);
        screen.allow_suggestions = true;
        screen.transaction = 1;
        screen.receive_suggestions(
            Suggestions {
                transaction: 1,
                start: 10,
                length: 2,
                matches: vec![("creative".into(), None)],
            },
            &Lang::empty(),
        );
        assert_eq!(screen.input.suggestion(), Some("eative"));
        screen.use_suggestion(completer);
        assert_eq!(screen.value(), "/gamemode creative");
        screen.transaction = 2;
        screen.suggestions = None;
        screen.receive_suggestions(
            Suggestions {
                transaction: 1,
                start: 10,
                length: 0,
                matches: vec![("x".into(), None)],
            },
            &Lang::empty(),
        );
        assert!(screen.suggestions.is_none(), "a stale answer is dropped");
    });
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
            screen.suggestions.is_none(),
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
            screen.suggestions.is_none(),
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
fn a_rejected_value_is_red_with_its_error() {
    with_completer(|completer| {
        let mut screen = ChatInput::new("/give -1", false, 0);
        screen.edited(&ChatSettings::default(), completer);
        let (_, colors) = screen.colors.clone().unwrap();
        assert_eq!(colors[6..], [colors::RED; 2]);
        assert_ne!(colors[1], colors::RED);
        let usage: Vec<String> = screen.usage.iter().map(StyledText::to_plain).collect();
        assert_eq!(
            usage,
            ["Integer must not be less than 0, found -1 at position 6: /give <--[HERE]"]
        );
    });
}

#[test]
fn a_cursor_before_the_slash_asks_for_nothing() {
    with_completer(|completer| {
        let mut screen = ChatInput::new("/sh recreate", false, 0);
        screen.input.set_cursor(0);
        screen.edited(&ChatSettings::default(), completer);
        assert_eq!(screen.usage, [] as [StyledText; 0]);
    });
}

#[test]
fn the_navigation_leaves_the_chat_its_keys() {
    use crate::overlay::Overlay;
    assert!(ChatInput::new("hi", false, 0).typing());
}

#[test]
fn unknown_parts_are_explained() {
    with_completer(|completer| {
        let usage = |text: &str| {
            let mut screen = ChatInput::new(text, false, 0);
            screen.edited(&ChatSettings::default(), completer);
            let lines = screen.usage.iter().map(StyledText::to_plain);
            lines.collect::<Vec<_>>()
        };
        assert_eq!(usage("/foo"), ["Unknown at position 1: /<--[HERE]"]);
        assert_eq!(
            usage("/gamemode x"),
            ["Incorrect at position 10: /gamemode <--[HERE]"]
        );
        assert_eq!(
            usage("/gamemode survival "),
            ["Incorrect at position 18: ...e survival<--[HERE]"]
        );
    });
}

#[test]
fn restricted_input_stays() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut chat = Chat::new(melon_net::play::chat::ChatTypes::default(), None, None);
        let mut sends = |text: &str| {
            let mut screen = ChatInput::new(text, false, 0);
            screen.abilities = ChatAbilities::new(ChatVisibility::System, false);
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
