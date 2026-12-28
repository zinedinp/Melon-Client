//! A line a command is typed in, with its colours, completions and usage
//! (vanilla `EditBox` with `CommandSuggestions`): the chat's and a command
//! block's.

mod draw;
mod suggest;
#[cfg(test)]
pub(crate) mod tests;

use crate::overlay::chat::abilities::ChatAbilities;
use crate::overlay::{OverlayAction, OverlayContext};
use crate::screen::TextEvent;
use crate::text::font::Font;
use crate::text::{StyledText, TextStyle, colors};
use crate::widgets::Rect;
use crate::widgets::text_input::TextInput;
use melon_assets::i18n::Lang;
use melon_net::play::chat::Suggestions;
use melon_net::play::chat::command_suggestions::{self, Known, SELECTOR_LEVEL, Source};
use melon_net::play::chat::commands::{CommandTree, ParseError, SpanKind};
use melon_settings::options::{ChatSettings, ChatVisibility};
use miraculix::cast::Cast;

pub(crate) use suggest::Completer;
use suggest::{Pending, SuggestionList};

/// `CommandSuggestions.ARGUMENT_STYLES`, one argument after the other.
const ARGUMENT_COLORS: [[f32; 3]; 5] = [
    colors::AQUA,
    colors::YELLOW,
    colors::GREEN,
    colors::LIGHT_PURPLE,
    colors::GOLD,
];

/// Which of vanilla's lines it is: what `CommandSuggestions` is made with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// `ChatScreen`'s: only a line with a `/` is a command, and the
    /// completions go above it.
    Chat,
    /// `AbstractCommandBlockEditScreen`'s: every line is a command, with or
    /// without its `/`, and the completions go below it.
    CommandBlock,
}

impl Form {
    /// `EditBox.setMaxLength`.
    const fn max_length(self) -> usize {
        match self {
            Self::Chat => super::chat::input::MAX_LENGTH,
            Self::CommandBlock => 32500,
        }
    }

    /// `suggestionLineLimit`.
    const fn lines(self) -> usize {
        match self {
            Self::Chat => 10,
            Self::CommandBlock => 7,
        }
    }

    /// Where the command starts in `line`, in bytes; `None` when it is none.
    fn command_start(self, line: &str) -> Option<usize> {
        match self {
            _ if line.starts_with('/') => Some(1),
            Self::Chat => None,
            Self::CommandBlock => Some(0),
        }
    }
}

/// What sending the line does.
#[derive(Clone, Copy, Default)]
struct Typed {
    /// `currentParseIsCommand`.
    command: bool,
    /// `currentParseIsMessage`: it sends a chat message, a command's argument too.
    message: bool,
}

pub(crate) struct CommandLine {
    pub(crate) input: TextInput,
    form: Form,
    suggestions: Option<SuggestionList>,
    /// How many completions show at once, as last drawn.
    lines: usize,
    /// The tree's completions while the server's are asked for.
    pending: Option<Pending>,
    transaction: i32,
    /// Whether the server's answer may open the list (`allowSuggestions`).
    allow_suggestions: bool,
    pub(crate) mouse: (f32, f32),
    /// `formatChat`.
    colors: Option<(String, Vec<[f32; 3]>)>,
    /// `commandUsage`.
    usage: Vec<StyledText>,
    /// The character the usage lines start over; at the screen's edge without one.
    usage_start: Option<usize>,
    /// `setRestrictions`.
    pub(crate) abilities: ChatAbilities,
    typed: Typed,
}

impl CommandLine {
    pub(crate) fn new(form: Form, initial: &str) -> Self {
        let mut input = TextInput::new(form.max_length());
        input.set_value(initial);
        Self {
            input,
            form,
            suggestions: None,
            lines: form.lines(),
            pending: None,
            transaction: 0,
            allow_suggestions: false,
            mouse: (0.0, 0.0),
            colors: None,
            usage: Vec::new(),
            usage_start: None,
            abilities: ChatAbilities::new(ChatVisibility::Full, false),
            typed: Typed::default(),
        }
    }

    pub(crate) fn value(&self) -> String {
        self.input.value()
    }

    /// `CommandSuggestions.isVisible`.
    pub(crate) const fn is_completing(&self) -> bool {
        self.suggestions.is_some()
    }

    /// `SuggestionsList.keyPressed`: whether the open list took `event`.
    pub(crate) fn list_key(&mut self, event: &TextEvent, completer: &Completer) -> bool {
        let Some(list) = &mut self.suggestions else {
            return false;
        };
        match event {
            TextEvent::Up | TextEvent::Down => {
                list.cycled = false;
                self.cycle(if matches!(event, TextEvent::Up) {
                    -1
                } else {
                    1
                });
                true
            }
            TextEvent::Tab { shift } => {
                if list.cycled {
                    self.cycle(if *shift { -1 } else { 1 });
                }
                self.use_suggestion(completer);
                true
            }
            _ => false,
        }
    }

    /// Tab with no list open: `showSuggestions` for a command, the players and
    /// the server's words for other text.
    pub(crate) fn complete(
        &mut self,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        self.allow_suggestions = true;
        if self.form.command_start(&self.value()).is_some() {
            return self.request(settings, true, completer);
        }
        self.suggest_names(completer.source.known);
        OverlayAction::None
    }

    /// `mouseScrolled`: whether the list is under the mouse, which it then scrolls.
    pub(crate) fn scroll_list(&mut self, step: f32, font: &Font, field: Rect) -> bool {
        if !self.over_suggestions(font, field) {
            return false;
        }
        let Some(list) = &mut self.suggestions else {
            return false;
        };
        let max = list.matches.len().saturating_sub(self.lines);
        let offset = (list.offset.nearest_as::<f32>() - step).saturating_as::<i64>();
        list.offset = offset
            .clamp(0, max.wrapping_as::<i64>())
            .wrapping_as::<usize>();
        true
    }

    /// `SuggestionsList.mouseClicked`: whether the list took the click, which it
    /// does even past its entries.
    pub(crate) fn click_list(&mut self, font: &Font, field: Rect, completer: &Completer) -> bool {
        if !self.over_suggestions(font, field) {
            return false;
        }
        if let Some(index) = self.suggestion_at(font, field) {
            self.select(index);
            self.use_suggestion(completer);
        }
        true
    }

    /// `setAllowSuggestions(false)`.
    pub(crate) fn forbid_suggestions(&mut self) {
        self.allow_suggestions = false;
        self.close_suggestions();
    }
}
