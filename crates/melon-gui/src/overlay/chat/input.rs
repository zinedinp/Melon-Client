//! Vanilla `ChatScreen` (T, or / for a command).

mod draw;
mod overlay;
#[cfg(test)]
mod tests;

use crate::hud::item_slot::ItemPainter;
use crate::overlay::chat::Chat;
use crate::overlay::command_line::{CommandLine, Completer, Form};
use crate::overlay::{OverlayAction, OverlayContext};
use crate::screen::{CursorKind, TextEvent};
use crate::text::font::Font;
use crate::text::{self, Hover, StyledText, TextStyle, colors};
use crate::widgets::text_input::Edit;
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_protocol::component::ClickEvent;
use melon_settings::options::{ChatSettings, ChatToggle};
use miraculix::cast::Cast;

/// `ChatScreen.input.setMaxLength(256)`.
pub(crate) const MAX_LENGTH: usize = 256;

/// Which of vanilla's screens it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// `ChatScreen`.
    World,
    /// `InBedChatScreen`: stays open on Enter, has the Leave Bed button.
    Bed,
}

pub struct ChatInput {
    line: CommandLine,
    history_pos: usize,
    history_buffer: String,
    /// Restored from a draft: grey and italic until edited.
    is_draft: bool,
    /// The left button went down on the input line and is still held.
    selecting: bool,
    cursor: CursorKind,
    place: Place,
}

impl ChatInput {
    /// `ChatScreen(initial, isDraft)`.
    #[must_use]
    pub fn new(initial: &str, is_draft: bool, history_len: usize) -> Self {
        Self {
            line: CommandLine::new(Form::Chat, initial),
            history_pos: history_len,
            history_buffer: String::new(),
            is_draft,
            selecting: false,
            cursor: CursorKind::Default,
            place: Place::World,
        }
    }

    /// `InBedChatScreen(initial, isDraft)`.
    #[must_use]
    pub fn in_bed(initial: &str, is_draft: bool, history_len: usize) -> Self {
        Self {
            place: Place::Bed,
            ..Self::new(initial, is_draft, history_len)
        }
    }

    pub fn value(&self) -> String {
        self.line.value()
    }

    fn set_value(&mut self, value: &str) {
        self.line.input.set_value(value);
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.line.mouse = (x, y);
    }

    /// A key or typed text.
    fn on_text(
        &mut self,
        event: &TextEvent,
        chat: &mut Chat,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        if self.line.list_key(event, completer) {
            // Taking a suggestion (`setValue`) ends a draft, as any edit does.
            self.is_draft &= !matches!(event, TextEvent::Tab { .. });
            return OverlayAction::None;
        }
        if self.is_draft && matches!(event, TextEvent::Backspace { .. }) {
            self.set_value("");
            return self.edited(settings, completer);
        }
        match self.line.input.handle(event) {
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
            TextEvent::Tab { .. } => return self.line.complete(settings, completer),
            TextEvent::Enter => {
                if !self.line.has_allowed_input() {
                    return OverlayAction::None;
                }
                let message = normalize(&self.value());
                if !message.is_empty() {
                    chat.add_recent(&message);
                }
                let close = self.place == Place::World;
                let send = OverlayAction::Send { message, close };
                if close {
                    return send;
                }
                chat.reset_scroll();
                self.set_value("");
                return OverlayAction::Sequence(vec![send, self.edited(settings, completer)]);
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
        let action = self.edited(settings, completer);
        self.line.forbid_suggestions();
        self.history_pos = pos;
        action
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
        if self.line.scroll_list(step, font, Self::field(size)) {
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
        let (mx, my) = self.line.mouse;
        let field = Self::field(size);
        if self.line.click_list(font, field, completer) {
            self.is_draft = false;
            return OverlayAction::None;
        }
        if field.contains(mx, my) {
            self.line.input.click(mx - self.line.text_x(field), shift);
            self.selecting = true;
            return OverlayAction::None;
        }
        if !shift && chat.is_over_queue(font, completer.lang, size.1, (mx, my)) {
            chat.accept_next_delayed(font);
            return OverlayAction::None;
        }
        let Some(style) = chat.style_at(font, size.1, mx, my) else {
            return OverlayAction::None;
        };
        if shift {
            if let Some(insertion) = &style.insertion {
                return self.insert(insertion, settings, completer);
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
            // `ChatScreen.handleClickEvent`: the restricted prompt.
            Some(ClickEvent::Custom { id, .. })
                if id == super::abilities::GO_TO_RESTRICTIONS_SCREEN =>
            {
                return OverlayAction::Restrictions;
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

    /// `ChatScreen.onEdited`.
    fn edited(&mut self, settings: &ChatSettings, completer: &Completer) -> OverlayAction {
        self.is_draft = false;
        self.line.edited(settings, completer)
    }

    fn insert(
        &mut self,
        text: &str,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        self.line.input.insert(text);
        self.edited(settings, completer)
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
