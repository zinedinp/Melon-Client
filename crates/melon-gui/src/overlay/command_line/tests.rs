use super::*;
use melon_net::play::chat::command_suggestions::Registries;
use melon_net::play::chat::commands::{Argument, Node, NodeKind, Parser};

/// Runs `f` with a command tree of `/gamemode` and `/give <count>` (at least 0),
/// and players Steve and alex.
pub(crate) fn with_completer(f: impl FnOnce(&Completer)) {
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

#[test]
fn a_suggestion_replaces_its_range() {
    with_completer(|completer| {
        let mut line = CommandLine::new(Form::Chat, "/gamemode cr");
        line.allow_suggestions = true;
        line.transaction = 1;
        line.receive_suggestions(
            Suggestions {
                transaction: 1,
                start: 10,
                length: 2,
                matches: vec![("creative".into(), None)],
            },
            &Lang::empty(),
        );
        assert_eq!(line.input.suggestion(), Some("eative"));
        line.use_suggestion(completer);
        assert_eq!(line.value(), "/gamemode creative");
        line.transaction = 2;
        line.suggestions = None;
        line.receive_suggestions(
            Suggestions {
                transaction: 1,
                start: 10,
                length: 0,
                matches: vec![("x".into(), None)],
            },
            &Lang::empty(),
        );
        assert!(line.suggestions.is_none(), "a stale answer is dropped");
    });
}

#[test]
fn a_rejected_value_is_red_with_its_error() {
    with_completer(|completer| {
        let mut line = CommandLine::new(Form::Chat, "/give -1");
        line.edited(&ChatSettings::default(), completer);
        let (_, colors) = line.colors.clone().unwrap();
        assert_eq!(colors[6..], [colors::RED; 2]);
        assert_ne!(colors[1], colors::RED);
        let usage: Vec<String> = line.usage.iter().map(StyledText::to_plain).collect();
        assert_eq!(
            usage,
            ["Integer must not be less than 0, found -1 at position 6: /give <--[HERE]"]
        );
    });
}

#[test]
fn a_cursor_before_the_slash_asks_for_nothing() {
    with_completer(|completer| {
        let mut line = CommandLine::new(Form::Chat, "/sh recreate");
        line.input.set_cursor(0);
        line.edited(&ChatSettings::default(), completer);
        assert_eq!(line.usage, [] as [StyledText; 0]);
    });
}

#[test]
fn unknown_parts_are_explained() {
    with_completer(|completer| {
        let usage = |text: &str| {
            let mut line = CommandLine::new(Form::Chat, text);
            line.edited(&ChatSettings::default(), completer);
            let lines = line.usage.iter().map(StyledText::to_plain);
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

/// The list's entries.
fn listed(line: &CommandLine) -> Vec<&str> {
    line.suggestions
        .iter()
        .flat_map(|list| &list.matches)
        .map(|(text, _)| text.as_str())
        .collect()
}

#[test]
fn a_command_block_needs_no_slash() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let edited = |form, text: &str| {
            let mut line = CommandLine::new(form, text);
            line.edited(&settings, completer);
            line
        };
        for text in ["gamemode ", "/gamemode "] {
            let line = edited(Form::CommandBlock, text);
            assert_eq!(listed(&line), ["creative", "survival"], "{text:?}");
        }
        assert_eq!(listed(&edited(Form::Chat, "gamemode ")), [""; 0]);
        let empty = edited(Form::CommandBlock, "");
        assert_eq!(listed(&empty), ["gamemode", "give"]);

        let mut line = edited(Form::CommandBlock, "gamemode c");
        assert!(line.list_key(&TextEvent::Tab { shift: false }, completer));
        assert_eq!(line.value(), "gamemode creative");
    });
}

#[test]
fn errors_without_a_slash_count_from_the_start() {
    with_completer(|completer| {
        let mut line = CommandLine::new(Form::CommandBlock, "give -1");
        line.edited(&ChatSettings::default(), completer);
        let (_, colors) = line.colors.clone().expect("a command's colours");
        assert_eq!(colors[5..], [colors::RED; 2]);
        assert_ne!(colors[4], colors::RED);
        let usage: Vec<String> = line.usage.iter().map(StyledText::to_plain).collect();
        assert_eq!(
            usage,
            ["Integer must not be less than 0, found -1 at position 5: give <--[HERE]"]
        );
    });
}

#[test]
fn few_lines_still_show_the_selected_completion() {
    with_completer(|completer| {
        // The command block's line, a keyboard close under it: room for one entry.
        let field = Rect::new(10.0, 50.0, 300.0, 20.0);
        let mut line = CommandLine::new(Form::CommandBlock, "");
        line.edited(&ChatSettings::default(), completer);
        line.cycle(1);
        crate::input_state::set_keyboard_area(Some(Rect::new(20.0, 85.0, 270.0, 150.0)));
        line.fit_list(field);
        crate::input_state::set_keyboard_area(None);
        let shown = |line: &CommandLine| {
            let list = line.suggestions.as_ref().expect("a list");
            (list.offset, list.offset + line.lines, list.selected)
        };
        assert_eq!(shown(&line), (1, 2, 1));
        line.fit_list(field);
        assert_eq!(shown(&line), (0, 7, 1), "all of it without the keyboard");
    });
}
