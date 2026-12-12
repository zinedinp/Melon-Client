//! Vanilla `ConfirmScreen`/`DisconnectedScreen`.

use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::text::font::LINE_HEIGHT;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, SPACING, WIDE_BUTTON_W};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Label, Ui};
use miraculix::cast::Cast;

/// The gap between the buttons of the row.
const BUTTON_GAP: f32 = 4.0;
/// `MultiLineLabel`'s width: the screen's less this.
const WRAP_MARGIN: f32 = 50.0;

/// What a button does when clicked.
pub(crate) type Choice = Box<dyn FnMut(&ScreenContext) -> ScreenAction>;

/// The copy button's id, apart from the row's indices.
const COPY: usize = usize::MAX;

pub struct DialogScreen {
    paragraphs: Vec<(Label, [f32; 4])>,
    /// The paragraphs wrapped for the current width and language.
    lines: Vec<(String, [f32; 4], f32)>,
    /// The buttons, by their index in `choices`.
    widgets: WidgetSet<usize>,
    choices: Vec<Choice>,
    /// Where each later row of buttons starts, as an index into `choices`.
    row_starts: Vec<usize>,
    /// What the button under the text copies (not in vanilla's).
    copy: Option<String>,
    width: f32,
}

impl DialogScreen {
    #[must_use]
    pub fn new() -> Self {
        Self {
            paragraphs: Vec::new(),
            lines: Vec::new(),
            widgets: WidgetSet::new(),
            choices: Vec::new(),
            row_starts: Vec::new(),
            copy: None,
            width: 0.0,
        }
    }

    /// Adds a button under the text that puts `text` on the clipboard: an
    /// error to paste into a report.
    #[must_use]
    pub fn copyable(mut self, text: impl Into<String>) -> Self {
        self.copy = Some(text.into());
        self.widgets = self.widgets.with_button(
            COPY,
            Button::sized("melon.copyError", WIDE_BUTTON_W, BUTTON_H),
        );
        self
    }

    /// The copy button was clicked: the text to the clipboard, the label
    /// says so.
    fn copy_clicked(&mut self) -> ScreenAction {
        let Some(text) = self.copy.clone() else {
            return ScreenAction::None;
        };
        self.widgets.button_mut(COPY).label = "melon.copied".into();
        ScreenAction::Clipboard(text)
    }

    /// Adds a paragraph of text.
    #[must_use]
    pub fn line(mut self, text: impl Into<Label>, color: [f32; 4]) -> Self {
        self.paragraphs.push((text.into(), color));
        self
    }

    /// Adds a button to the row.
    #[must_use]
    pub fn button(
        mut self,
        label: impl Into<Label>,
        width: f32,
        choice: impl FnMut(&ScreenContext) -> ScreenAction + 'static,
    ) -> Self {
        let index = self.choices.len();
        self.widgets = self
            .widgets
            .with_button(index, Button::sized(label, width, BUTTON_H));
        self.choices.push(Box::new(choice));
        self
    }

    /// Puts the buttons added after this on a row of their own, like `BackupConfirmScreen`'s
    /// Cancel under its two choices.
    #[must_use]
    pub fn new_row(mut self) -> Self {
        self.row_starts.push(self.choices.len());
        self
    }

    /// The button rows, each a range of `choices` indices.
    fn rows(&self) -> Vec<std::ops::Range<usize>> {
        let mut bounds = vec![0];
        bounds.extend(&self.row_starts);
        bounds.push(self.choices.len());
        bounds.windows(2).map(|pair| pair[0]..pair[1]).collect()
    }

    fn choose(&mut self, index: usize, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        if index == COPY {
            return self.copy_clicked();
        }
        (self.choices[index])(ctx)
    }
}

impl Default for DialogScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl Screen for DialogScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.width = width;
        let font = &ctx.assets.font;
        let wrapped: Vec<Vec<String>> = self
            .paragraphs
            .iter()
            .map(|(text, _)| font.wrap(text.resolve(ctx.lang), width - WRAP_MARGIN))
            .collect();
        let copy_h = if self.copy.is_some() {
            BUTTON_H + SPACING
        } else {
            0.0
        };
        let text_h: f32 = wrapped
            .iter()
            .map(|lines| lines.len().nearest_as::<f32>() * LINE_HEIGHT + SPACING)
            .sum::<f32>()
            + copy_h;
        let rows = self.rows();
        let buttons_h = rows.len().nearest_as::<f32>() * (BUTTON_H + BUTTON_GAP) - BUTTON_GAP;
        let mut y = ((height - text_h - buttons_h) / 2.0).floor();
        self.lines.clear();
        for (lines, &(_, color)) in wrapped.into_iter().zip(&self.paragraphs) {
            for line in lines {
                self.lines.push((line, color, y));
                y += LINE_HEIGHT;
            }
            y += SPACING;
        }
        if self.copy.is_some() {
            self.widgets.centered_row(&[COPY], width, y, BUTTON_GAP);
            y += copy_h;
        }
        for row in rows {
            let ids: Vec<usize> = row.collect();
            self.widgets.centered_row(&ids, width, y, BUTTON_GAP);
            y += BUTTON_H + BUTTON_GAP;
        }
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.click(x, y) {
            Some(index) => self.choose(index, ctx),
            None => ScreenAction::None,
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(index) => self.choose(index, ctx),
            _ => ScreenAction::None,
        }
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let center = self.width / 2.0;
        for (text, color, y) in &self.lines {
            ui.centered(text, center, *y, *color);
        }
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_button_copies_the_text_and_says_so() {
        let mut dialog = DialogScreen::new()
            .line("connect.failed", [1.0; 4])
            .line("the reason".to_owned(), [1.0; 4])
            .copyable("the reason")
            .button("gui.back", WIDE_BUTTON_W, |_| ScreenAction::Back);
        assert!(matches!(
            dialog.copy_clicked(),
            ScreenAction::Clipboard(text) if text == "the reason"
        ));
        assert!(matches!(
            dialog.widgets.button(COPY).label,
            Label::Key("melon.copied")
        ));
        assert_eq!(dialog.choices.len(), 1, "the row keeps only its own");
    }

    #[test]
    fn a_new_row_starts_with_the_next_button() {
        let dialog = DialogScreen::new()
            .button("gui.yes", 150.0, |_| ScreenAction::None)
            .button("gui.no", 150.0, |_| ScreenAction::None)
            .new_row()
            .button("gui.cancel", 150.0, |_| ScreenAction::Back);
        assert_eq!(dialog.rows(), vec![0..2, 2..3]);
        assert_eq!(DialogScreen::new().rows(), vec![0..0]);
    }
}
