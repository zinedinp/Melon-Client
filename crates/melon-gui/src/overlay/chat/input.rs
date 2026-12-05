//! Vanilla `ChatScreen` (T, or / for a command).

use melon_protocol::component::ClickEvent;

use crate::hud::item_slot::ItemPainter;
use crate::overlay::chat::Chat;
use crate::overlay::container_input::MouseButtonKind;
use crate::overlay::{ChatExit, Overlay, OverlayAction, OverlayContext, OverlayDraw, OverlayKind};
use crate::screen::TextEvent;
use crate::text::font::Font;
use crate::text::{self, Hover, StyledText, TextStyle, colors};
use crate::widgets::text_input::{Edit, TextInput};
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;
use melon_net::play::chat::Suggestions;
use melon_net::play::chat::command_suggestions::{self, Known, SELECTOR_LEVEL, Source};
use melon_net::play::chat::commands::{CommandTree, SpanKind};
use melon_settings::input::InputBind;
use melon_settings::options::{ChatSettings, ChatVisibility};

/// `ChatScreen.input.setMaxLength(256)`.
const MAX_LENGTH: usize = 256;
/// `CommandSuggestions`' `lineCount`.
const SUGGESTION_LINES: usize = 10;
/// `EditBox.DEFAULT_TEXT_COLOR`.
const TEXT_COLOR: [f32; 3] = [224.0 / 255.0; 3];
const SUGGESTION_COLOR: [f32; 3] = [170.0 / 255.0; 3];
const SUGGESTION_SELECTED: [f32; 3] = [1.0, 1.0, 0.0];
/// `CommandSuggestions.ARGUMENT_STYLES`, one argument after the other.
const ARGUMENT_COLORS: [[f32; 3]; 5] = [
    colors::AQUA,
    colors::YELLOW,
    colors::GREEN,
    colors::LIGHT_PURPLE,
    colors::GOLD,
];
/// `CommandSuggestions.USAGE_OFFSET_FROM_BOTTOM`.
const USAGE_OFFSET: f32 = 27.0;

mod draw;
mod suggest;

use melon_settings::options::ChatToggle;
use miraculix::cast::Cast;
use suggest::{Completer, Pending, SuggestionList};

pub struct ChatInput {
    input: TextInput,
    history_pos: usize,
    history_buffer: String,
    /// Restored from a draft: grey and italic until edited.
    is_draft: bool,
    suggestions: Option<SuggestionList>,
    /// The tree's completions while the server's are asked for.
    pending: Option<Pending>,
    transaction: i32,
    /// Whether the server's answer may open the list (`allowSuggestions`).
    allow_suggestions: bool,
    mouse: (f32, f32),
    /// The left button went down on the input line and is still held.
    selecting: bool,
    /// `formatChat`.
    colors: Option<(String, Vec<[f32; 3]>)>,
    /// `commandUsage`.
    usage: Vec<StyledText>,
    /// The character the usage lines start over.
    usage_start: usize,
}

impl ChatInput {
    /// `ChatScreen(initial, isDraft)`.
    #[must_use]
    pub fn new(initial: &str, is_draft: bool, history_len: usize) -> Self {
        let mut input = TextInput::new(MAX_LENGTH);
        input.set_value(initial);
        Self {
            input,
            history_pos: history_len,
            history_buffer: String::new(),
            is_draft,
            suggestions: None,
            pending: None,
            transaction: 0,
            allow_suggestions: false,
            mouse: (0.0, 0.0),
            selecting: false,
            colors: None,
            usage: Vec::new(),
            usage_start: 0,
        }
    }

    pub fn value(&self) -> String {
        self.input.value()
    }

    fn set_value(&mut self, value: &str) {
        self.input.set_value(value);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
    }

    /// A key or typed text.
    fn on_text(
        &mut self,
        event: &TextEvent,
        chat: &mut Chat,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        // `SuggestionsList.keyPressed`.
        if let Some(list) = &mut self.suggestions {
            match event {
                TextEvent::Up | TextEvent::Down => {
                    list.cycled = false;
                    self.cycle(if matches!(event, TextEvent::Up) {
                        -1
                    } else {
                        1
                    });
                    return OverlayAction::None;
                }
                TextEvent::Tab { shift } => {
                    if list.cycled {
                        self.cycle(if *shift { -1 } else { 1 });
                    }
                    self.use_suggestion(completer);
                    return OverlayAction::None;
                }
                _ => {}
            }
        }
        if self.is_draft && matches!(event, TextEvent::Backspace { .. }) {
            self.set_value("");
            return self.edited(settings, completer);
        }
        match self.input.handle(event) {
            Edit::Changed => return self.edited(settings, completer),
            Edit::Moved => return OverlayAction::None,
            Edit::Ignored => {}
        }
        match event {
            TextEvent::Up => return self.move_in_history(-1, chat, settings, completer),
            TextEvent::Down => return self.move_in_history(1, chat, settings, completer),
            TextEvent::PageUp => {
                chat.scroll_by(chat.lines_per_page(true).wrapping_as::<i32>() - 1);
            }
            TextEvent::PageDown => {
                chat.scroll_by(-(chat.lines_per_page(true).wrapping_as::<i32>()) + 1);
            }
            // `CommandSuggestions.keyPressed`: Tab opens the list (`showSuggestions`).
            TextEvent::Tab { .. } => {
                self.allow_suggestions = true;
                if self.value().starts_with('/') {
                    return self.request(settings, true, completer);
                }
                self.suggest_names(completer.source.known);
            }
            TextEvent::Enter => {
                let message = normalize(&self.value());
                if !may_send(&message, settings) {
                    return OverlayAction::None;
                }
                if !message.is_empty() {
                    chat.add_recent(&message);
                }
                return OverlayAction::Send(message);
            }
            _ => {}
        }
        OverlayAction::None
    }

    /// `moveInHistory`: each `setValue` is an edit (`onEdited`).
    fn move_in_history(
        &mut self,
        step: i32,
        chat: &Chat,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        let max = chat.history.len();
        let pos = (self.history_pos.wrapping_as::<i32>() + step)
            .clamp(0, max.wrapping_as::<i32>())
            .wrapping_as::<usize>();
        if pos == self.history_pos {
            return OverlayAction::None;
        }
        if pos == max {
            self.history_pos = max;
            let buffer = self.history_buffer.clone();
            self.set_value(&buffer);
            return self.edited(settings, completer);
        }
        if self.history_pos == max {
            self.history_buffer = self.value();
        }
        let entry = chat.history.get(pos).unwrap_or_default().to_owned();
        self.set_value(&entry);
        let _ = self.edited(settings, completer);
        // `setAllowSuggestions(false)`.
        self.allow_suggestions = false;
        self.suggestions = None;
        self.input.set_suggestion(None);
        self.history_pos = pos;
        OverlayAction::None
    }

    /// `mouseScrolled`: the list under the mouse scrolls, else the chat.
    fn on_scroll(
        &mut self,
        lines: f32,
        shift: bool,
        chat: &mut Chat,
        font: &Font,
        size: (f32, f32),
    ) {
        let step = lines.clamp(-1.0, 1.0);
        if self.over_suggestions(font, size)
            && let Some(list) = &mut self.suggestions
        {
            let max = list.matches.len().saturating_sub(SUGGESTION_LINES);
            let offset = (list.offset.nearest_as::<f32>() - step).saturating_as::<i64>();
            list.offset = offset
                .clamp(0, max.wrapping_as::<i64>())
                .wrapping_as::<usize>();
            return;
        }
        let amount = if shift { step } else { step * 7.0 };
        chat.scroll_by(amount.saturating_as::<i32>());
    }

    /// `mouseClicked`: a completion, the queue line, or chat text.
    fn on_click(
        &mut self,
        chat: &mut Chat,
        font: &Font,
        size: (f32, f32),
        shift: bool,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        let (mx, my) = self.mouse;
        // `SuggestionsList.mouseClicked`: the list takes the click even past its entries.
        if self.over_suggestions(font, size) {
            if let Some(index) = self.suggestion_at(font, size) {
                self.select(index);
                self.use_suggestion(completer);
            }
            return OverlayAction::None;
        }
        if mx >= 4.0 && my >= size.1 - 12.0 && my < size.1 {
            self.input.click(mx - Self::text_x(), shift);
            self.selecting = true;
            return OverlayAction::None;
        }
        if chat.is_over_queue(font, completer.lang, size.1, (mx, my)) {
            chat.accept_next_delayed(font);
            return OverlayAction::None;
        }
        let Some(style) = chat.style_at(font, size.1, mx, my) else {
            return OverlayAction::None;
        };
        if shift {
            if let Some(insertion) = &style.insertion {
                self.insert(insertion, settings, completer);
            }
            return OverlayAction::None;
        }
        match style.click.as_deref() {
            Some(ClickEvent::OpenUrl { url }) => {
                if settings.toggles.on(ChatToggle::Links) {
                    return OverlayAction::OpenUrl(url.clone());
                }
            }
            Some(ClickEvent::RunCommand { command }) => {
                return OverlayAction::RunCommand(command.clone());
            }
            Some(ClickEvent::SuggestCommand { command }) => {
                let command = command.clone();
                self.set_value(&command);
                return self.edited(settings, completer);
            }
            Some(ClickEvent::CopyToClipboard { value }) => {
                return OverlayAction::Copy(value.clone());
            }
            // Only the client makes these (a saved screenshot), never a server.
            Some(ClickEvent::OpenFile { path }) => {
                return OverlayAction::OpenFile(path.clone());
            }
            // `ChatScreen.handleClickEvent` → `defaultHandleGameClickEvent`.
            Some(event @ (ClickEvent::ShowDialog { .. } | ClickEvent::Custom { .. })) => {
                return OverlayAction::Dialog(melon_net::dialog::DialogClick::from_event(
                    event.clone(),
                ));
            }
            _ => {}
        }
        OverlayAction::None
    }

    fn insert(&mut self, text: &str, settings: &ChatSettings, completer: &Completer) {
        self.input.insert(text);
        let _ = self.edited(settings, completer);
    }

    /// The unsent text, for the next opening (`removed`'s draft). A restored draft
    /// left untouched is kept as it was.
    pub fn draft(&self) -> Option<String> {
        let value = self.value();
        (!value.trim().is_empty()).then_some(value)
    }
}

/// Java's `Character.isWhitespace`: no non-breaking spaces, but the separators U+001C to U+001F.
fn java_whitespace(c: char) -> bool {
    (c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{85}' | '\u{2007}' | '\u{202f}'))
        || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// `normalizeChatMessage`: commons' `normalizeSpace` of the trimmed text (each
/// U+00A0 becomes a space, runs of other whitespace one space), cut to 256
/// UTF-16 units (`trimChatMessage`).
#[must_use]
pub fn normalize(message: &str) -> String {
    let java_trim = |s: &str| s.trim_matches(|c: char| c <= ' ').to_owned();
    let mut out = String::new();
    let mut spaces = 0;
    for c in java_trim(message).chars() {
        if java_whitespace(c) {
            if spaces == 0 && !out.is_empty() {
                out.push(' ');
            }
            spaces += 1;
        } else {
            out.push(if c == '\u{a0}' { ' ' } else { c });
            spaces = 0;
        }
    }
    let mut units = 0;
    java_trim(&out)
        .chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= MAX_LENGTH
        })
        .collect()
}

/// `ChatAbilities` for the chat visibility.
fn may_send(message: &str, settings: &ChatSettings) -> bool {
    match settings.visibility {
        ChatVisibility::Full => true,
        ChatVisibility::System => message.starts_with('/') || message.is_empty(),
        ChatVisibility::Hidden => message.is_empty(),
    }
}

impl Overlay for ChatInput {
    fn kind(&self) -> OverlayKind {
        OverlayKind::Chat
    }

    fn mouse_moved(&mut self, x: f32, y: f32, dragging: bool, _ctx: &mut OverlayContext) {
        self.on_mouse_move(x, y);
        self.selecting &= dragging;
        if self.selecting {
            self.input.drag(x - Self::text_x());
        }
    }

    fn mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        ctx: &mut OverlayContext,
    ) -> OverlayAction {
        if !pressed || button != MouseButtonKind::Left {
            return OverlayAction::None;
        }
        let known = Completer::known(ctx);
        let completer = Completer::new(ctx, &known);
        self.on_click(
            ctx.chat,
            ctx.font,
            ctx.size,
            ctx.shift,
            ctx.chat_settings,
            &completer,
        )
    }

    fn scroll(&mut self, lines: f32, ctx: &mut OverlayContext) {
        self.on_scroll(lines, ctx.shift, ctx.chat, ctx.font, ctx.size);
    }

    /// `ChatScreen.init`'s `updateCommandInfo`.
    fn opened(&mut self, ctx: &mut OverlayContext) {
        let known = Completer::known(ctx);
        let completer = Completer::new(ctx, &known);
        self.update_command_info(&completer, false);
    }

    fn key(
        &mut self,
        _bind: Option<&InputBind>,
        text: &[TextEvent],
        ctx: &mut OverlayContext,
    ) -> Vec<OverlayAction> {
        let known = Completer::known(ctx);
        let mut actions = Vec::new();
        for event in text {
            let completer = Completer::new(ctx, &known);
            let action = self.on_text(event, ctx.chat, ctx.chat_settings, &completer);
            let sent = matches!(action, OverlayAction::Send(_));
            if !matches!(action, OverlayAction::None) {
                actions.push(action);
            }
            if sent {
                break;
            }
        }
        actions
    }

    fn escape(&mut self) -> OverlayAction {
        if self.close_suggestions() {
            OverlayAction::None
        } else {
            OverlayAction::Close(ChatExit::Intentional)
        }
    }

    /// `ChatScreen.removed`.
    fn closed(&mut self, exit: ChatExit, ctx: &mut OverlayContext) {
        ctx.chat.reset_scroll();
        let keep = match exit {
            ChatExit::Interrupted => true,
            ChatExit::Intentional => ctx.chat_settings.toggles.on(ChatToggle::SaveDrafts),
            ChatExit::Done => false,
        };
        ctx.chat.draft = if keep { self.draft() } else { None };
    }

    fn receive_suggestions(&mut self, suggestions: Suggestions, lang: &Lang) {
        ChatInput::receive_suggestions(self, suggestions, lang);
    }

    fn draw(&mut self, ui: &mut OverlayDraw) {
        self.draw_screen(
            ui.draw_list,
            ui.painter,
            ui.chat,
            ui.chat_settings,
            ui.lang,
            ui.size,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_net::play::chat::command_suggestions::Registries;
    use melon_net::play::chat::commands::{Argument, Node, NodeKind, Parser};

    /// Runs `f` with a command tree of `/gamemode` and `/give <count>` (at least 0),
    /// and players Steve and alex.
    fn with_completer(f: impl FnOnce(&Completer)) {
        let node = |kind, children: &[usize]| Node {
            kind,
            executable: true,
            children: children.to_vec(),
            redirect: None,
        };
        let literal =
            |name: &str, children: &[usize]| node(NodeKind::Literal(name.into()), children);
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
            screen.update_command_info(completer, false);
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
            screen.update_command_info(completer, false);
            assert_eq!(screen.usage, [] as [StyledText; 0]);
        });
    }
}
