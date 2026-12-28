use super::*;
use crate::overlay::command_line::tests::with_completer;
use melon_protocol::component::Component;

/// A 427x240 GUI.
const SIZE: (f32, f32) = (427.0, 240.0);
const PLACED: Options = Options {
    mode: Mode::Redstone,
    conditional: false,
    automatic: false,
};

fn says(command: &str, output: Option<&str>) -> CommandBlock {
    CommandBlock {
        command: command.to_owned(),
        track_output: true,
        last_output: output.map(Component::text),
    }
}

/// The edit screen of a block the server said holds `block`.
fn loaded(block: &CommandBlock, options: Options) -> CommandBlockOverlay {
    let mut screen = CommandBlockOverlay::block([1, 64, 2], PLACED, SIZE);
    screen.receive_command_block(block, options, &Lang::empty());
    screen
}

/// What `action` tells the server, if it does.
fn sent(action: OverlayAction) -> Option<CommandEdit> {
    match action {
        OverlayAction::SetCommand(edit) => Some(edit),
        OverlayAction::Sequence(actions) => actions.into_iter().find_map(sent),
        _ => None,
    }
}

fn middle(screen: &CommandBlockOverlay, part: Part) -> (f32, f32) {
    let (_, rect) = screen
        .layout()
        .buttons()
        .find(|&(found, _)| found == part)
        .expect("the screen has the button");
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

#[test]
fn nothing_is_sent_before_the_server_said_what_the_block_holds() {
    let mut screen = CommandBlockOverlay::block([1, 64, 2], PLACED, SIZE);
    assert_eq!(sent(screen.done()), None);
    let press = |screen: &CommandBlockOverlay, part| screen.button_at(middle(screen, part));
    assert_eq!(press(&screen, Part::Done), None);
    assert_eq!(press(&screen, Part::Mode), None);
    assert_eq!(press(&screen, Part::Cancel), Some(Part::Cancel));

    screen.receive_command_block(&says("say hi", None), PLACED, &Lang::empty());
    assert_eq!(press(&screen, Part::Done), Some(Part::Done));
    let edit = sent(screen.press(Part::Done, false)).expect("what was edited");
    assert_eq!(edit.command, "say hi");
}

#[test]
fn done_sends_what_the_buttons_say() {
    let from_server = Options {
        mode: Mode::Sequence,
        conditional: true,
        automatic: true,
    };
    let mut screen = loaded(&says("say hi", Some("[12:00:00] hi")), from_server);
    screen.press(Part::Mode, false);
    screen.press(Part::Conditional, false);
    screen.press(Part::Track, false);
    let edit = sent(screen.done()).expect("what was edited");
    assert_eq!(
        edit,
        CommandEdit {
            holder: CommandHolder::Block {
                pos: [1, 64, 2],
                options: Options {
                    mode: Mode::Auto,
                    conditional: false,
                    automatic: true,
                },
            },
            command: "say hi".to_owned(),
            track_output: false,
        }
    );
    // Shift steps back.
    screen.press(Part::Mode, true);
    screen.press(Part::Mode, true);
    let CommandHolder::Block { options, .. } = screen.holder else {
        panic!("a block stays one");
    };
    assert_eq!(options.mode, Mode::Redstone);
}

#[test]
fn the_last_output_shows_while_it_is_tracked() {
    let mut screen = loaded(&says("say hi", Some("[12:00:00] hi")), PLACED);
    assert_eq!(screen.previous.value(), "[12:00:00] hi");
    screen.press(Part::Track, false);
    assert_eq!(screen.previous.value(), "-");
    screen.press(Part::Track, false);
    assert_eq!(screen.previous.value(), "[12:00:00] hi");

    // With nothing to show the field isn't there.
    let empty = loaded(&says("say hi", None), PLACED);
    let field = empty.layout().previous();
    assert_eq!(empty.field_at((field.x + 1.0, field.y + 1.0)), None);
}

#[test]
fn a_minecart_is_filled_at_once_and_has_no_options() {
    let cart = CommandBlockOverlay::minecart(7, &says("say hi", None), SIZE, &Lang::empty());
    let parts: Vec<Part> = cart.layout().buttons().map(|(part, _)| part).collect();
    assert_eq!(parts, [Part::Track, Part::Done, Part::Cancel]);
    let edit = sent(cart.done()).expect("what was edited");
    assert_eq!(edit.holder, CommandHolder::Minecart { entity: 7 });
    assert_eq!(edit.command, "say hi");
}

#[test]
fn the_last_output_can_be_selected_but_not_changed() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut screen = loaded(&says("say hi", Some("hi")), PLACED);
        screen.focus = Field::Previous;
        for event in [
            TextEvent::SelectAll,
            TextEvent::Char('x'),
            TextEvent::Backspace { word: false },
        ] {
            screen.on_text(&event, &settings, completer);
        }
        assert_eq!(screen.previous.value(), "hi");
        assert_eq!(screen.previous.selected(), "hi");
        assert_eq!(screen.line.value(), "say hi");
    });
}

#[test]
fn completions_take_tab_and_enter_still_sends() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut screen = loaded(&says("", None), PLACED);
        assert!(!screen.takes_tab());
        for c in "gamemode c".chars() {
            screen.on_text(&TextEvent::Char(c), &settings, completer);
        }
        assert!(screen.takes_tab());
        screen.on_text(&TextEvent::Tab { shift: false }, &settings, completer);
        let enter = screen.on_text(&TextEvent::Enter, &settings, completer);
        let edit = sent(enter).expect("what was edited");
        assert_eq!(edit.command, "gamemode creative");
        // The first Escape closes the list, the second the screen.
        assert!(matches!(screen.escape(), OverlayAction::None));
        assert!(matches!(screen.escape(), OverlayAction::Close(_)));
    });
}

#[test]
fn a_controllers_tab_opens_the_closed_completions() {
    with_completer(|completer| {
        let settings = ChatSettings::default();
        let mut screen = loaded(&says("gamemode ", None), PLACED);
        assert!(screen.completes() && !screen.takes_tab());
        let tab = TextEvent::Tab { shift: false };
        screen.on_text(&tab, &settings, completer);
        assert_eq!(
            (screen.takes_tab(), screen.line.value()),
            (true, "gamemode ".to_owned())
        );
        screen.on_text(&TextEvent::Down, &settings, completer);
        screen.on_text(&tab, &settings, completer);
        assert_eq!(screen.line.value(), "gamemode survival");
    });
}
