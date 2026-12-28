//! Drawing a command line, its completions and its usage.

use super::{Cast, CommandLine, Font, Form, Rect, StyledText, TextStyle, colors};
use crate::hud::item_slot::ItemPainter;
use crate::input_state;
use crate::text;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;

/// `EditBox.DEFAULT_TEXT_COLOR`.
const TEXT_COLOR: [f32; 3] = [224.0 / 255.0; 3];
const SUGGESTION_COLOR: [f32; 3] = [170.0 / 255.0; 3];
const SUGGESTION_SELECTED: [f32; 3] = [1.0, 1.0, 0.0];
/// `CommandSuggestions.LINE_HEIGHT`.
const LINE_HEIGHT: f32 = 12.0;

impl Form {
    /// `fillColor`: behind the completions and the usage.
    const fn fill(self) -> [f32; 4] {
        match self {
            Self::Chat => argb(0xD000_0000),
            Self::CommandBlock => argb(0x8000_0000),
        }
    }

    /// `EditBox.getInnerWidth` of the box `field`.
    fn inner_width(self, field: Rect) -> f32 {
        match self {
            Self::Chat => field.w,
            Self::CommandBlock => field.w - 8.0,
        }
    }

    /// `EditBox.updateTextPosition`: where the text of the box `field` starts.
    fn text_at(self, field: Rect) -> (f32, f32) {
        match self {
            Self::Chat => (field.x, field.y),
            Self::CommandBlock => (field.x + 4.0, field.y + ((field.h - 8.0) / 2.0).trunc()),
        }
    }

    /// `SuggestionsList`'s `listX` before what it completes, and `listY` with
    /// `shown` entries.
    fn list_at(self, field: Rect, shown: usize) -> (f32, f32) {
        match self {
            Self::Chat => {
                let height = shown.nearest_as::<f32>() * LINE_HEIGHT;
                (-1.0, field.y - 3.0 - height)
            }
            Self::CommandBlock => (0.0, field.y + field.h + 1.0),
        }
    }

    /// How many completions show for the box `field`: as many as a controller's
    /// keyboard at `keyboard` leaves free, at least one.
    fn lines_beside(self, field: Rect, keyboard: Option<Rect>) -> usize {
        let Some(keyboard) = keyboard else {
            return self.lines();
        };
        let (_, top) = self.list_at(field, 0);
        let room = match self {
            Self::Chat => top - keyboard.bottom(),
            Self::CommandBlock => keyboard.y - top,
        };
        (room / LINE_HEIGHT)
            .saturating_as::<usize>()
            .clamp(1, self.lines())
    }

    /// `extractUsage`'s `lineY`.
    fn usage_y(self, field: Rect, line: usize) -> f32 {
        let below = line.nearest_as::<f32>() * LINE_HEIGHT;
        match self {
            Self::Chat => field.y - 15.0 - below,
            Self::CommandBlock => field.y + field.h + 2.0 + below,
        }
    }
}

impl CommandLine {
    /// Where the text starts in the box `field`.
    pub(crate) fn text_x(&self, field: Rect) -> f32 {
        self.form.text_at(field).0
    }

    /// `CommandSuggestions.getScreenX`: from the box's edge, not from where
    /// the text is scrolled to.
    fn screen_x(&self, font: &Font, field: Rect, before: &str, width: f32) -> f32 {
        let right = field.x + self.form.inner_width(field) - width;
        (field.x + font.text_width(before).ceil())
            .min(right)
            .max(0.0)
    }

    /// Shows as many completions as fit now, the selected one among them.
    pub(super) fn fit_list(&mut self, field: Rect) {
        self.lines = self.form.lines_beside(field, input_state::keyboard_area());
        if let Some(list) = &mut self.suggestions {
            let first = (list.selected + 1).saturating_sub(self.lines);
            let last = list.matches.len().saturating_sub(self.lines);
            list.offset = list.offset.min(last);
            if self.lines < self.form.lines() {
                // Few lines: the selected one is always one of them.
                list.offset = list.offset.clamp(first, list.selected.max(first));
            }
        }
    }

    /// The completion list's `rect`: x, top of the first line, width, lines shown.
    fn suggestion_box(&self, font: &Font, field: Rect) -> Option<(f32, f32, f32, usize)> {
        let list = self.suggestions.as_ref()?;
        let shown = list.matches.len().min(self.lines);
        let widest = list
            .matches
            .iter()
            .map(|(m, _)| font.text_width(m).ceil())
            .fold(0.0, f32::max);
        let prefix: String = list.original.chars().take(list.start).collect();
        let (left, top) = self.form.list_at(field, shown);
        let x = self.screen_x(font, field, &prefix, widest) + left;
        Some((x, top, widest + 1.0, shown))
    }

    /// Whether the mouse is in the completion list (`Rect2i.contains`).
    pub(crate) fn over_suggestions(&self, font: &Font, field: Rect) -> bool {
        let Some((x, top, width, shown)) = self.suggestion_box(font, field) else {
            return false;
        };
        let height = shown.nearest_as::<f32>() * LINE_HEIGHT;
        Rect::new(x, top, width, height).contains(self.mouse.0, self.mouse.1)
    }

    /// The entry under the mouse, if it is one.
    pub(super) fn suggestion_at(&self, font: &Font, field: Rect) -> Option<usize> {
        let (_, top, _, _) = self.suggestion_box(font, field)?;
        let list = self.suggestions.as_ref()?;
        let index = list.offset + ((self.mouse.1 - top) / LINE_HEIGHT).saturating_as::<usize>();
        (self.over_suggestions(font, field) && index < list.matches.len()).then_some(index)
    }

    /// `SuggestionsList.extractRenderState`'s hover: the line under a moved mouse is selected.
    fn hover_suggestions(&mut self, font: &Font, field: Rect) {
        let Some((x, top, width, shown)) = self.suggestion_box(font, field) else {
            return;
        };
        let (mx, my) = self.mouse;
        let Some(list) = &mut self.suggestions else {
            return;
        };
        if list.last_mouse == (mx, my) {
            return;
        }
        list.last_mouse = (mx, my);
        let offset = list.offset;
        for row in 0..shown {
            let y = top + row.nearest_as::<f32>() * LINE_HEIGHT;
            if mx > x && mx < x + width && my > y && my < y + LINE_HEIGHT {
                self.select(offset + row);
            }
        }
    }

    /// The text in its colours in the box `field`, with the cursor when `focused`;
    /// `plain` is its style in place of the command's colours.
    pub(crate) fn draw_text(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        field: Rect,
        plain: Option<&TextStyle>,
        focused: bool,
    ) {
        let font = painter.font;
        let width = self.form.inner_width(field);
        let (x, y) = self.form.text_at(field);
        let (start, end) = self.input.window(font, width);
        let shown = self.input.slice(start, end);
        let mut line = StyledText::default();
        match (plain, &self.colors) {
            (Some(style), _) => line.push(&shown, style),
            (None, Some((value, colors))) if *value == self.value() => {
                for (c, &color) in shown.chars().zip(&colors[start..]) {
                    let mut buffer = [0; 4];
                    line.push(c.encode_utf8(&mut buffer), &TextStyle::colored(color));
                }
            }
            (None, _) => line.push(&shown, &TextStyle::colored(TEXT_COLOR)),
        }
        let paint = painter.paint(TEXT_COLOR);
        text::draw(draw_list, &paint, &line, x, y);
        self.input.draw_cursor(
            draw_list,
            painter.glyphs(),
            (start, end),
            (x, y, width),
            [TEXT_COLOR[0], TEXT_COLOR[1], TEXT_COLOR[2], 1.0],
            focused,
        );
    }

    /// `extractUsage`: the usage of the command typed, unless completions are open.
    pub(crate) fn draw_usage(&self, draw_list: &mut DrawList, painter: ItemPainter, field: Rect) {
        if self.suggestions.is_some() || self.usage.is_empty() {
            return;
        }
        let font = painter.font;
        let width = self
            .usage
            .iter()
            .map(|line| text::width(font, line))
            .fold(0.0, f32::max);
        let x = self.usage_start.map_or(0.0, |start| {
            self.screen_x(font, field, &self.input.slice(0, start), width)
        });
        for (i, line) in self.usage.iter().enumerate() {
            let y = self.form.usage_y(field, i);
            draw_list.push_fill(
                painter.white,
                x - 1.0,
                y,
                width + 2.0,
                LINE_HEIGHT,
                self.form.fill(),
            );
            text::draw(draw_list, &painter.paint(colors::WHITE), line, x, y + 2.0);
        }
    }

    /// `extractSuggestions`: the completion list; whether a hovered entry's
    /// tooltip is drawn. `size` is the screen's.
    pub(crate) fn draw_suggestions(
        &mut self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        field: Rect,
        size: (f32, f32),
    ) -> bool {
        let font = painter.font;
        self.fit_list(field);
        self.hover_suggestions(font, field);
        let (Some((x, top, list_width, shown)), Some(list)) =
            (self.suggestion_box(font, field), &self.suggestions)
        else {
            return false;
        };
        let fill = self.form.fill();
        let more_above = list.offset > 0;
        let more_below = list.matches.len() > list.offset + shown;
        let bottom = top + shown.nearest_as::<f32>() * LINE_HEIGHT;
        if more_above || more_below {
            draw_list.push_fill(painter.white, x, top - 1.0, list_width, 1.0, fill);
            draw_list.push_fill(painter.white, x, bottom, list_width, 1.0, fill);
            // White dots on every other pixel where more entries are.
            let dots = (list_width.saturating_as::<usize>()).div_ceil(2);
            for (more, y) in [(more_above, top - 1.0), (more_below, bottom)] {
                if more {
                    for i in 0..dots {
                        let dot_x = x + (2 * i).nearest_as::<f32>();
                        draw_list.push_fill(painter.white, dot_x, y, 1.0, 1.0, [1.0; 4]);
                    }
                }
            }
        }
        let mut hovered = false;
        for row in 0..shown {
            let index = list.offset + row;
            let y = top + row.nearest_as::<f32>() * LINE_HEIGHT;
            draw_list.push_fill(painter.white, x, y, list_width, LINE_HEIGHT, fill);
            let color = if index == list.selected {
                SUGGESTION_SELECTED
            } else {
                SUGGESTION_COLOR
            };
            let (text, _) = &list.matches[index];
            font.push_text(
                draw_list,
                painter.font_textures,
                text,
                x + 1.0,
                y + 2.0,
                [color[0], color[1], color[2], 1.0],
            );
            let (mx, my) = self.mouse;
            hovered |= mx > x && mx < x + list_width && my > y && my < y + LINE_HEIGHT;
        }
        // The selected entry's tooltip while the mouse is over the list.
        let Some(tooltip) = list.matches[list.selected].1.as_ref().filter(|_| hovered) else {
            return false;
        };
        painter.tooltip_lines(draw_list, std::slice::from_ref(tooltip), self.mouse, size);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_controllers_keyboard_leaves_the_completions_beside_the_line() {
        let chat = Rect::new(4.0, 228.0, 316.0, 12.0);
        let top = Rect::new(20.0, 8.0, 270.0, 150.0);
        assert_eq!(Form::Chat.lines_beside(chat, None), 10);
        // From 158 to 225.
        assert_eq!(Form::Chat.lines_beside(chat, Some(top)), 5);
        let block = Rect::new(10.0, 50.0, 300.0, 20.0);
        let below = |y| Some(Rect::new(20.0, y, 270.0, 150.0));
        assert_eq!(Form::CommandBlock.lines_beside(block, below(84.0)), 1);
        assert_eq!(Form::CommandBlock.lines_beside(block, below(60.0)), 1);
        assert_eq!(Form::CommandBlock.lines_beside(block, below(180.0)), 7);
    }

    #[test]
    fn completions_go_above_the_chat_and_below_a_command_block() {
        // A 320x240 GUI: `height - 12 - 3 - lines * 12`, and vanilla's fixed 72 - 1.
        let chat = Rect::new(4.0, 228.0, 316.0, 12.0);
        assert_eq!(Form::Chat.list_at(chat, 2), (-1.0, 201.0));
        assert_eq!(Form::Chat.usage_y(chat, 1), 240.0 - 27.0 - 12.0);
        let block = Rect::new(10.0, 50.0, 300.0, 20.0);
        assert_eq!(Form::CommandBlock.list_at(block, 7), (0.0, 71.0));
        assert_eq!(Form::CommandBlock.usage_y(block, 1), 84.0);
        assert_eq!(Form::CommandBlock.text_at(block), (14.0, 56.0));
    }
}
