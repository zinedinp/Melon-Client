//! The text and cursor behind every text field.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use crate::screen::TextEvent;
use crate::text::font::{Font, Glyphs};
use melon_base::gfx::quad::{BlendMode, DrawList};

/// `TextCursorUtils.isCursorVisible`.
pub(crate) fn cursor_visible(since: Instant) -> bool {
    (since.elapsed().as_millis() / 300).is_multiple_of(2)
}

/// `MouseHandler.DOUBLE_CLICK_THRESHOLD_MS`.
const DOUBLE_CLICK: Duration = Duration::from_millis(250);

/// `StringUtil.isAllowedChatCharacter`: no `§`, controls or DEL.
pub(crate) fn allowed(c: char) -> bool {
    c != '§' && c >= ' ' && c != '\u{7f}'
}

/// The length Java counts (`String.length`): UTF-16 units.
pub(crate) fn java_len(chars: &[char]) -> usize {
    chars.iter().map(|c| c.len_utf16()).sum()
}

/// How many of `chars` fit in `max` UTF-16 units, never splitting a pair.
fn fitting(chars: impl IntoIterator<Item = char>, max: usize) -> Vec<char> {
    let mut used = 0;
    chars
        .into_iter()
        .take_while(|c| {
            used += c.len_utf16();
            used <= max
        })
        .collect()
}

/// What one [`TextEvent`] did to a [`TextInput`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edit {
    /// The text changed (re-run a search filter, ask for completions).
    Changed,
    /// Only the cursor moved.
    Moved,
    /// The event isn't a text edit (Enter, Tab, Up, ...).
    Ignored,
}

#[derive(Clone)]
pub struct TextInput {
    chars: Vec<char>,
    /// Character index, `0..=chars.len()`.
    cursor: usize,
    /// `EditBox.highlightPos`.
    highlight: usize,
    /// `EditBox.setMaxLength`, in UTF-16 units as Java counts.
    max_len: usize,
    /// `EditBox.focusedTime`: the cursor blinks from here.
    blink_start: Instant,
    /// `EditBox.displayPos`.
    display_start: Cell<usize>,
    /// The positions `EditBox.scrollTo` was called with since the last draw.
    scroll_to: RefCell<Vec<usize>>,
    /// The text an input method is composing at the cursor.
    preedit: String,
    /// The advance of each character shown, from `display_start`, as last drawn.
    advances: RefCell<Vec<f32>>,
    /// Insert was pressed: typing replaces the character after the cursor.
    overwrite: bool,
    /// `EditBox.suggestion`: grey text after the cursor when it is at the end.
    suggestion: Option<String>,
    /// The last click, for double clicks.
    last_click: Option<Instant>,
    /// `EditBox.textShadow`.
    shadow: bool,
}

impl TextInput {
    /// No length limit.
    pub(crate) const UNLIMITED: usize = usize::MAX;

    #[must_use]
    pub fn new(max_len: usize) -> Self {
        Self {
            chars: Vec::new(),
            cursor: 0,
            highlight: 0,
            max_len,
            blink_start: Instant::now(),
            display_start: Cell::new(0),
            scroll_to: RefCell::new(Vec::new()),
            preedit: String::new(),
            advances: RefCell::new(Vec::new()),
            overwrite: false,
            suggestion: None,
            last_click: None,
            shadow: true,
        }
    }

    /// `EditBox.setTextShadow(false)`.
    #[must_use]
    pub(crate) fn without_shadow(mut self) -> Self {
        self.shadow = false;
        self
    }

    /// The text or the cursor's `_`, shadowed or not.
    fn push_text(
        &self,
        draw_list: &mut DrawList,
        Glyphs { font, pages, .. }: Glyphs<'_>,
        text: &str,
        (x, y): (f32, f32),
        color: [f32; 4],
    ) {
        if self.shadow {
            font.push_text(draw_list, pages, text, x, y, color);
        } else {
            font.push_text_flat(draw_list, pages, text, x, y, color);
        }
    }

    pub fn value(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }

    pub fn len(&self) -> usize {
        self.chars.len()
    }

    pub fn chars(&self) -> &[char] {
        &self.chars
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// `moveCursorTo(pos, false)`: the cursor there, nothing selected.
    pub fn set_cursor(&mut self, cursor: usize) {
        self.move_to(cursor, false);
    }

    /// `EditBox.moveCursorTo`: with `extend` the selection grows to it.
    fn move_to(&mut self, cursor: usize, extend: bool) {
        self.cursor = cursor.min(self.chars.len());
        self.scroll_to.get_mut().push(self.cursor);
        if !extend {
            self.set_highlight(self.cursor);
        }
    }

    /// `EditBox.setHighlightPos`.
    fn set_highlight(&mut self, highlight: usize) {
        self.highlight = highlight.min(self.chars.len());
        self.scroll_to.get_mut().push(self.highlight);
    }

    /// The selection, as a character range; empty when nothing is selected.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.highlight)..self.cursor.max(self.highlight)
    }

    /// `EditBox.getHighlighted`.
    pub fn selected(&self) -> String {
        let range = self.selection();
        self.slice(range.start, range.end)
    }

    /// `EditBox.setMaxLength`: the text is cut to fit.
    pub(crate) fn set_max_len(&mut self, max_len: usize) {
        self.max_len = max_len;
        if java_len(&self.chars) > max_len {
            self.chars = fitting(self.chars.iter().copied(), max_len);
            self.cursor = self.cursor.min(self.chars.len());
            self.highlight = self.highlight.min(self.chars.len());
        }
    }

    /// `EditBox.setValue`: cut to the maximum length, cursor at the end.
    pub fn set_value(&mut self, value: &str) {
        self.chars = fitting(value.chars(), self.max_len);
        self.move_to(self.chars.len(), false);
    }

    pub fn clear(&mut self) {
        self.set_value("");
    }

    /// The characters shown from `display_start` in `width` pixels
    /// (`EditBox.getInnerWidth`), after the queued `EditBox.scrollTo` calls.
    pub fn window(&self, font: &Font, width: f32) -> (usize, usize) {
        // `Font.plainSubstrByWidth`: how many characters fit.
        let fit = |chars: &mut dyn Iterator<Item = &char>| {
            let mut used = 0.0;
            chars
                .take_while(|&&c| {
                    used += font.advance(c);
                    used <= width
                })
                .count()
        };
        let len = self.chars.len();
        let mut start = self.display_start.get().min(len);
        for pos in self.scroll_to.borrow_mut().drain(..) {
            let pos = pos.min(len);
            let last = start + fit(&mut self.chars[start..].iter());
            if pos == start {
                start = start.saturating_sub(fit(&mut self.chars.iter().rev()));
            }
            if pos > last {
                start += pos - last;
            } else if pos <= start {
                start = pos;
            }
            start = start.min(len);
        }
        self.display_start.set(start);
        let mut advances = self.advances.borrow_mut();
        advances.clear();
        let mut end = start;
        let mut used = 0.0;
        while end < len {
            let w = font.advance(self.chars[end]);
            if used + w > width {
                break;
            }
            advances.push(w);
            used += w;
            end += 1;
        }
        (start, end)
    }

    /// Whether the cursor is a bar between characters rather than `_` after the text.
    fn inserting(&self) -> bool {
        self.cursor < self.chars.len() || java_len(&self.chars) >= self.max_len
    }

    /// `EditBox.extractWidgetRenderState`'s `cursorX` for the window `(start, end)`.
    fn cursor_x(&self, font: &Font, (start, end): (usize, usize), x: f32, width: f32) -> f32 {
        if self.cursor < start || self.cursor > end {
            return if self.cursor > start { x + width } else { x };
        }
        if start == end {
            return x;
        }
        let after = x + font.text_width(&self.slice(start, self.cursor)).ceil() + 1.0;
        if self.inserting() { after - 1.0 } else { after }
    }

    /// The selection, then the cursor (`TextCursorUtils`), over text drawn at `(x, y)`
    /// in `width` pixels.
    pub(crate) fn draw_cursor(
        &self,
        draw_list: &mut DrawList,
        glyphs: Glyphs<'_>,
        window: (usize, usize),
        (x, y, width): (f32, f32, f32),
        color: [f32; 4],
        focused: bool,
    ) {
        let Glyphs { font, pages, white } = glyphs;
        let cursor_x = self.cursor_x(font, window, x, width);
        if let Some(suggestion) = self.suggestion.as_deref().filter(|_| !self.inserting()) {
            let grey = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, color[3]];
            font.push_text(draw_list, pages, suggestion, cursor_x - 1.0, y, grey);
        }
        self.draw_selection(draw_list, glyphs, window, (x, y), (cursor_x, x + width));
        if !focused {
            return;
        }
        crate::ime::note_cursor(cursor_x, y, 9.0);
        if !self.preedit.is_empty() {
            self.draw_preedit(draw_list, glyphs, (cursor_x, y), color);
            return;
        }
        let (start, end) = window;
        if !self.cursor_visible() || self.cursor < start || self.cursor > end {
            return;
        }
        if self.overwrite && self.cursor < self.chars.len() {
            let width = font.advance(self.chars[self.cursor]) - 1.0;
            draw_list.push_fill(white, cursor_x, y + 8.0, width.max(1.0), 1.0, color);
        } else if self.inserting() {
            draw_list.push_fill(white, cursor_x, y - 1.0, 1.0, 11.0, color);
        } else {
            self.push_text(draw_list, glyphs, "_", (cursor_x, y), color);
        }
    }

    /// The text being composed, over what follows the cursor.
    fn draw_preedit(
        &self,
        draw_list: &mut DrawList,
        glyphs: Glyphs<'_>,
        (x, y): (f32, f32),
        color: [f32; 4],
    ) {
        let Glyphs { font, pages, white } = glyphs;
        let width = font.text_width(&self.preedit);
        draw_list.push_fill(white, x, y - 1.0, width + 1.0, 10.0, [0.0, 0.0, 0.0, 0.85]);
        font.push_text(draw_list, pages, &self.preedit, x, y, color);
        draw_list.push_fill(white, x, y + 8.0, width, 1.0, color);
        if cursor_visible(self.blink_start) {
            draw_list.push_fill(white, x + width, y - 1.0, 1.0, 10.0, color);
        }
    }

    /// The grey suggestion after the cursor.
    #[cfg(test)]
    pub(crate) fn suggestion(&self) -> Option<&str> {
        self.suggestion.as_deref()
    }

    /// The text being composed (empty when none).
    #[cfg(test)]
    pub(crate) fn preedit(&self) -> &str {
        &self.preedit
    }

    /// The text at `(x, y)` in `width` pixels (`EditBox.getInnerWidth`), scrolled to the cursor.
    pub fn draw(
        &self,
        draw_list: &mut DrawList,
        glyphs: Glyphs<'_>,
        (x, y): (f32, f32),
        width: f32,
        color: [f32; 4],
        focused: bool,
    ) {
        let window = self.window(glyphs.font, width);
        let shown = self.slice(window.0, window.1);
        self.push_text(draw_list, glyphs, &shown, (x, y), color);
        self.draw_cursor(draw_list, glyphs, window, (x, y, width), color, focused);
    }

    /// `GuiGraphicsExtractor.textHighlight` from the cursor to the highlight, kept left of `right`.
    fn draw_selection(
        &self,
        draw_list: &mut DrawList,
        glyphs: Glyphs<'_>,
        (start, end): (usize, usize),
        (x, y): (f32, f32),
        (cursor_x, right): (f32, f32),
    ) {
        let Glyphs { font, white, .. } = glyphs;
        let highlight = self.highlight.clamp(start, end);
        if highlight == self.cursor {
            return;
        }
        let highlight_x = x + font.text_width(&self.slice(start, highlight)).ceil();
        let (a, b) = (cursor_x.min(right), (highlight_x - 1.0).min(right));
        let (x0, x1) = (a.min(b), a.max(b));
        let (top, bottom) = (y - 1.0, y + 10.0);
        draw_list.set_blend(BlendMode::Invert);
        draw_list.push_fill(white, x0, top, x1 - x0, bottom - top, [1.0; 4]);
        draw_list.set_blend(BlendMode::Additive);
        draw_list.push_fill(white, x0, top, x1 - x0, bottom - top, [0.0, 0.0, 1.0, 1.0]);
        draw_list.set_blend(BlendMode::Alpha);
    }

    /// The text between two character indices.
    pub fn slice(&self, start: usize, end: usize) -> String {
        let end = end.min(self.chars.len());
        self.chars[start.min(end)..end].iter().collect()
    }

    /// `EditBox.findClickedPositionInText`: the character a click `x`
    pub(crate) fn position_at(&self, x: f32) -> usize {
        let mut at = self.display_start.get();
        let mut used = 0.0;
        for &w in self.advances.borrow().iter() {
            used += w;
            if used > x.floor() {
                break;
            }
            at += 1;
        }
        at.min(self.chars.len())
    }

    /// `EditBox.onClick` at `x` pixels right of where the text starts.
    pub fn click(&mut self, x: f32, shift: bool) {
        let now = Instant::now();
        let double = self
            .last_click
            .is_some_and(|last| now.duration_since(last) < DOUBLE_CLICK);
        self.last_click = Some(now);
        let at = self.position_at(x);
        if double {
            self.move_to(self.word_position_from(at, false), false);
            self.move_to(self.word_position_from(at, true), true);
        } else {
            self.move_to(at, shift);
        }
    }

    /// `EditBox.onDrag`: the selection follows the mouse.
    pub fn drag(&mut self, x: f32) {
        self.move_to(self.position_at(x), true);
    }

    /// `EditBox.setSuggestion`.
    pub(crate) fn set_suggestion(&mut self, suggestion: Option<String>) {
        self.suggestion = suggestion;
    }

    /// Insert is on: typing replaces what follows the cursor.
    pub fn overwrite(&self) -> bool {
        self.overwrite
    }

    /// The text left of the cursor.
    pub(crate) fn before_cursor(&self) -> String {
        self.slice(0, self.cursor)
    }

    pub(crate) fn cursor_visible(&self) -> bool {
        cursor_visible(self.blink_start)
    }

    /// Restarts the blink, so the cursor shows right after a key or focus.
    pub(crate) fn restart_blink(&mut self) {
        self.blink_start = Instant::now();
    }

    /// `EditBox.insertText`.
    pub fn insert(&mut self, text: &str) -> bool {
        self.preedit.clear();
        let range = self.selection();
        let mut overwrite = self.overwrite && range.is_empty();
        let selected = java_len(&self.chars[range.clone()]);
        let mut room = self
            .max_len
            .saturating_add(selected)
            .saturating_sub(java_len(&self.chars));
        if room == 0 && !overwrite {
            return false;
        }
        let mut changed = !range.is_empty();
        self.chars.drain(range.clone());
        self.cursor = range.start;
        for c in text.chars().filter(|&c| allowed(c)) {
            overwrite &= self.cursor < self.chars.len();
            let freed = if overwrite {
                self.chars[self.cursor].len_utf16()
            } else {
                0
            };
            if c.len_utf16() > room.saturating_add(freed) {
                break;
            } else if overwrite {
                changed |= self.chars[self.cursor] != c;
                room = room.saturating_add(freed) - c.len_utf16();
                self.chars[self.cursor] = c;
            } else {
                room -= c.len_utf16();
                self.chars.insert(self.cursor, c);
                changed = true;
            }
            self.cursor += 1;
        }
        self.move_to(self.cursor, false);
        changed
    }

    /// `EditBox.getWordPosition(dir)` from the cursor.
    fn word_position(&self, forward: bool) -> usize {
        self.word_position_from(self.cursor, forward)
    }

    /// `EditBox.getWordPosition(dir, from)`.
    fn word_position_from(&self, from: usize, forward: bool) -> usize {
        let mut at = from.min(self.chars.len());
        let len = self.chars.len();
        if forward {
            at = self.chars[at..]
                .iter()
                .position(|&c| c == ' ')
                .map_or(len, |i| at + i);
            while at < len && self.chars[at] == ' ' {
                at += 1;
            }
        } else {
            while at > 0 && self.chars[at - 1] == ' ' {
                at -= 1;
            }
            while at > 0 && self.chars[at - 1] != ' ' {
                at -= 1;
            }
        }
        at
    }

    /// `EditBox.deleteCharsToPos`.
    fn delete_to(&mut self, to: usize) -> Edit {
        if self.chars.is_empty() {
            return Edit::Moved;
        }
        if self.cursor != self.highlight {
            self.insert("");
            return Edit::Changed;
        }
        let (start, end) = (to.min(self.cursor), to.max(self.cursor));
        if start == end {
            return Edit::Moved;
        }
        self.chars.drain(start..end);
        self.move_to(start, false);
        Edit::Changed
    }

    /// One key or typed character: the editing and cursor keys.
    pub fn handle(&mut self, event: &TextEvent) -> Edit {
        let changed = |changed: bool| if changed { Edit::Changed } else { Edit::Moved };
        match *event {
            TextEvent::Preedit(ref text) => {
                self.preedit = text.chars().filter(|&c| allowed(c)).collect();
                Edit::Moved
            }
            TextEvent::Char(c) if allowed(c) => {
                let mut buffer = [0; 4];
                changed(self.insert(c.encode_utf8(&mut buffer)))
            }
            TextEvent::Paste(ref text) => changed(self.insert(text)),
            TextEvent::Backspace { word } => {
                let to = if word {
                    self.word_position(false)
                } else {
                    self.cursor.saturating_sub(1)
                };
                self.delete_to(to)
            }
            TextEvent::Delete { word } => {
                let to = if word {
                    self.word_position(true)
                } else {
                    (self.cursor + 1).min(self.chars.len())
                };
                self.delete_to(to)
            }
            TextEvent::Left { shift, word } => {
                let to = if word {
                    self.word_position(false)
                } else {
                    self.cursor.saturating_sub(1)
                };
                self.move_to(to, shift);
                Edit::Moved
            }
            TextEvent::Right { shift, word } => {
                let to = if word {
                    self.word_position(true)
                } else {
                    self.cursor + 1
                };
                self.move_to(to, shift);
                Edit::Moved
            }
            TextEvent::Home { shift } => {
                self.move_to(0, shift);
                Edit::Moved
            }
            TextEvent::End { shift } => {
                self.move_to(self.chars.len(), shift);
                Edit::Moved
            }
            TextEvent::SelectAll => {
                self.move_to(self.chars.len(), false);
                self.set_highlight(0);
                Edit::Moved
            }
            TextEvent::Copy => {
                melon_base::platform::copy_to_clipboard(&self.selected());
                Edit::Moved
            }
            TextEvent::Insert => {
                self.overwrite = !self.overwrite;
                Edit::Moved
            }
            TextEvent::Cut => {
                melon_base::platform::copy_to_clipboard(&self.selected());
                changed(self.insert(""))
            }
            _ => Edit::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_at_the_cursor_and_respects_the_maximum() {
        let mut input = TextInput::new(5);
        assert_eq!(input.handle(&TextEvent::Char('a')), Edit::Changed);
        assert_eq!(
            input.handle(&TextEvent::Paste("bc\nd".into())),
            Edit::Changed
        );
        assert_eq!(input.value(), "abcd");
        input.handle(&TextEvent::Home { shift: false });
        input.handle(&TextEvent::Right {
            shift: false,
            word: false,
        });
        assert_eq!(input.handle(&TextEvent::Char('x')), Edit::Changed);
        assert_eq!(input.value(), "axbcd");
        assert_eq!(input.handle(&TextEvent::Char('y')), Edit::Moved);
        assert_eq!(
            input.handle(&TextEvent::Backspace { word: false }),
            Edit::Changed
        );
        assert_eq!(input.value(), "abcd");
        assert_eq!(input.before_cursor(), "a");
        assert_eq!(input.handle(&TextEvent::Enter), Edit::Ignored);
    }

    #[test]
    fn filters_like_vanilla_and_counts_java_length() {
        let mut input = TextInput::new(4);
        input.handle(&TextEvent::Paste("\u{a7}a\u{7f}b\u{1f600}\u{1f600}".into()));
        assert_eq!(input.value(), "ab\u{1f600}");
        assert_eq!(input.handle(&TextEvent::Char('\u{a7}')), Edit::Ignored);
        input.set_value("\u{1f600}\u{1f600}\u{1f600}");
        assert_eq!(input.value(), "\u{1f600}\u{1f600}");
    }

    #[test]
    fn composed_text_waits_beside_the_value_until_it_is_committed() {
        let mut input = TextInput::new(TextInput::UNLIMITED);
        input.handle(&TextEvent::Char('a'));
        input.handle(&TextEvent::Preedit("zhong".into()));
        assert_eq!(input.preedit(), "zhong");
        assert_eq!(input.value(), "a");
        input.handle(&TextEvent::Preedit("zh\u{7}".into()));
        assert_eq!(input.preedit(), "zh");
        input.handle(&TextEvent::Preedit(String::new()));
        for c in "中".chars() {
            input.handle(&TextEvent::Char(c));
        }
        assert_eq!(input.value(), "a中");
        assert_eq!(input.preedit(), "");
        input.handle(&TextEvent::Preedit("x".into()));
        input.handle(&TextEvent::Char('b'));
        assert_eq!(input.preedit(), "");
    }

    #[test]
    fn insert_overwrites_until_pressed_again() {
        let mut input = TextInput::new(4);
        input.set_value("abcd");
        input.set_cursor(1);
        input.handle(&TextEvent::Insert);
        assert_eq!(input.handle(&TextEvent::Paste("XY".into())), Edit::Changed);
        assert_eq!(input.value(), "aXYd");
        input.handle(&TextEvent::Paste("ZW".into()));
        assert_eq!(input.value(), "aXYZ");
        input.set_cursor(0);
        assert_eq!(input.handle(&TextEvent::Char('a')), Edit::Moved);
        input.handle(&TextEvent::Insert);
        input.set_value("ab");
        input.set_cursor(0);
        input.handle(&TextEvent::Char('x'));
        assert_eq!(input.value(), "xab");
    }

    #[test]
    fn clicks_place_the_cursor_and_double_clicks_take_the_word() {
        let mut input = TextInput::new(TextInput::UNLIMITED);
        input.set_value("say hello");
        *input.advances.borrow_mut() = vec![6.0; 9];
        input.click(13.0, false);
        assert_eq!(input.cursor(), 2);
        assert!(input.selection().is_empty());
        input.last_click = None;
        input.click(500.0, false);
        assert_eq!(input.cursor(), 9);
        input.last_click = None;
        input.click(-3.0, true);
        assert_eq!(input.selected(), "say hello");
        input.last_click = None;
        input.click(25.0, false);
        input.drag(54.0);
        assert_eq!(input.selected(), "hello");
        input.last_click = None;
        input.click(40.0, false);
        input.click(40.0, false);
        assert_eq!(input.selected(), "hello");
    }

    #[test]
    fn selections_words_and_replacing() {
        let left = |shift, word| TextEvent::Left { shift, word };
        let right = |shift, word| TextEvent::Right { shift, word };
        let mut input = TextInput::new(TextInput::UNLIMITED);
        input.set_value("/give  @a diamond");
        input.handle(&left(false, true));
        assert_eq!(input.cursor(), 10);
        input.handle(&left(false, true));
        assert_eq!(input.cursor(), 7);
        input.handle(&right(false, true));
        assert_eq!(input.cursor(), 10);
        input.handle(&right(true, true));
        assert_eq!(input.selected(), "diamond");
        input.handle(&TextEvent::Paste("stone".into()));
        assert_eq!(input.value(), "/give  @a stone");
        assert!(input.selection().is_empty());
        input.handle(&TextEvent::SelectAll);
        assert_eq!(input.selected(), "/give  @a stone");
        assert_eq!(
            input.handle(&TextEvent::Backspace { word: false }),
            Edit::Changed
        );
        assert!(input.is_empty());
        input.set_value("say hello world");
        input.handle(&TextEvent::Backspace { word: true });
        assert_eq!(input.value(), "say hello ");
        input.handle(&TextEvent::Home { shift: true });
        assert_eq!(input.selected(), "say hello ");
        input.handle(&right(false, false));
        assert!(input.selection().is_empty());
    }
}
