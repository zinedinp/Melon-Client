//! Drawing the chat input.

use super::{
    Chat, ChatInput, ChatSettings, CursorKind, DrawList, Font, Hover, ItemPainter, Lang,
    OverlayContext, Place, SUGGESTION_COLOR, SUGGESTION_LINES, SUGGESTION_SELECTED, StyledText,
    TEXT_COLOR, TextStyle, USAGE_OFFSET, argb, colors, text,
};
use crate::overlay::chat::sprites::{ChatTextures, LOCK_SIZE};
use crate::widgets::Rect;
use miraculix::cast::Cast;

/// Room right of the input for Melon's signing lock: the lock and 2 pixels on each side.
const LOCK_ROOM: f32 = 2.0 + LOCK_SIZE[0];

/// `InBedChatScreen.leaveBedButton`'s bounds.
fn leave_bed_button((width, height): (f32, f32)) -> Rect {
    Rect::new((width / 2.0).floor() - 100.0, height - 40.0, 200.0, 20.0)
}

impl ChatInput {
    /// Whether the mouse is on the in-bed chat's Leave Bed.
    pub(super) fn over_leave_bed(&self, size: (f32, f32)) -> bool {
        self.place == Place::Bed && leave_bed_button(size).contains(self.mouse.0, self.mouse.1)
    }

    fn draw_leave_bed(
        &self,
        draw_list: &mut DrawList,
        (painter, textures): (ItemPainter, &ChatTextures),
        lang: &Lang,
        size: (f32, f32),
    ) {
        let button = leave_bed_button(size);
        let sprite = if self.over_leave_bed(size) {
            textures.button_highlighted
        } else {
            textures.button
        };
        sprite.draw(draw_list, button.x, button.y, button.w, button.h);
        let label = StyledText::plain(lang.get("multiplayer.stopSleeping"));
        let x = button.x + ((button.w - text::width(painter.font, &label)) / 2.0).round();
        let paint = painter.paint(colors::WHITE);
        text::draw(draw_list, &paint, &label, x, button.y + 6.0);
    }

    /// The input's text left of the box's edge and its x.
    pub(super) fn text_x() -> f32 {
        4.0
    }

    /// The completion list's `rect`: x, top of the first line, width, lines shown.
    /// `getScreenX` measures from the text's start, not from where it is scrolled to.
    fn suggestion_box(&self, font: &Font, size: (f32, f32)) -> Option<(f32, f32, f32, usize)> {
        let list = self.suggestions.as_ref()?;
        let shown = list.matches.len().min(SUGGESTION_LINES);
        let widest = list
            .matches
            .iter()
            .map(|(m, _)| font.text_width(m).ceil())
            .fold(0.0, f32::max);
        let prefix: String = list.original.chars().take(list.start).collect();
        let screen_x = Self::text_x() + font.text_width(&prefix).ceil();
        let x = screen_x.min(size.0 - widest).max(0.0) - 1.0;
        let top = size.1 - 12.0 - 3.0 - shown.nearest_as::<f32>() * 12.0;
        Some((x, top, widest + 1.0, shown))
    }

    /// Whether the mouse is in the completion list (`Rect2i.contains`).
    pub(super) fn over_suggestions(&self, font: &Font, size: (f32, f32)) -> bool {
        let Some((x, top, width, shown)) = self.suggestion_box(font, size) else {
            return false;
        };
        let (mx, my) = self.mouse;
        (x..x + width).contains(&mx) && (top..top + shown.nearest_as::<f32>() * 12.0).contains(&my)
    }

    /// The entry under the mouse, if it is one.
    pub(super) fn suggestion_at(&self, font: &Font, size: (f32, f32)) -> Option<usize> {
        let (_, top, _, _) = self.suggestion_box(font, size)?;
        let list = self.suggestions.as_ref()?;
        let index = list.offset + ((self.mouse.1 - top) / 12.0).saturating_as::<usize>();
        (self.over_suggestions(font, size) && index < list.matches.len()).then_some(index)
    }

    /// `SuggestionsList.extractRenderState`'s hover: the line under a moved mouse is selected.
    fn hover_suggestions(&mut self, font: &Font, size: (f32, f32)) {
        let Some((x, top, width, shown)) = self.suggestion_box(font, size) else {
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
            let y = top + row.nearest_as::<f32>() * 12.0;
            if mx > x && mx < x + width && my > y && my < y + 12.0 {
                self.select(offset + row);
            }
        }
    }

    /// What the mouse is over asks for: text that does something, the input or the
    /// completion list, the last drawn on top.
    pub(super) fn cursor_at(&self, ctx: &OverlayContext) -> CursorKind {
        let (font, size, mouse) = (ctx.font, ctx.size, self.mouse);
        if self.over_suggestions(font, size) {
            return CursorKind::Pointer;
        }
        if self.over_leave_bed(size) {
            return CursorKind::Pointer;
        }
        if mouse.0 >= 4.0 && (size.1 - 12.0..size.1).contains(&mouse.1) {
            return CursorKind::Text;
        }
        let clickable = ctx
            .chat
            .style_at(font, size.1, mouse.0, mouse.1)
            .is_some_and(|style| style.click.is_some() || (ctx.shift && style.insertion.is_some()));
        if clickable || ctx.chat.is_over_queue(font, ctx.lang, size.1, mouse) {
            CursorKind::Pointer
        } else {
            CursorKind::Default
        }
    }

    /// The input's width; narrower by the lock's room while it shows (Melon only).
    fn input_width(chat: &Chat, width: f32) -> f32 {
        width - 4.0 - chat.lock().map_or(0.0, |_| LOCK_ROOM)
    }

    /// Where the lock's body starts, and whether the mouse is over it.
    fn lock_spot(&self, size: (f32, f32)) -> ((f32, f32), bool) {
        let (width, height) = size;
        let [lock_width, lock_height] = LOCK_SIZE;
        let (x, y) = (width - 2.0 - lock_width, height - 1.0 - lock_height);
        let (mx, my) = self.mouse;
        let hovered = (x..x + lock_width).contains(&mx) && (y..y + lock_height).contains(&my);
        ((x, y), hovered)
    }

    /// `extractRenderState`.
    pub(super) fn draw_screen(
        &mut self,
        draw_list: &mut DrawList,
        (painter, textures): (ItemPainter, &ChatTextures),
        chat: &Chat,
        settings: &ChatSettings,
        lang: &Lang,
        size: (f32, f32),
    ) {
        let (width, height) = size;
        let font = painter.font;
        // `Options.getBackgroundColor(Integer.MIN_VALUE)`.
        let alpha = settings.world_background_opacity(128.0 / 255.0);
        if self.place == Place::Bed {
            self.draw_leave_bed(draw_list, (painter, textures), lang, size);
        }
        let input_width = Self::input_width(chat, width);
        draw_list.push_fill(
            painter.white,
            2.0,
            height - 14.0,
            input_width,
            12.0,
            [0.0, 0.0, 0.0, alpha],
        );
        let lock_spot = self.lock_spot(size);
        if let Some(lock) = chat.lock() {
            let ((x, y), _) = lock_spot;
            textures.draw_lock(draw_list, lock, x, y);
        }
        let (start, end) = self.input.window(font, input_width);
        let shown = self.input.slice(start, end);
        let style = if self.is_draft {
            TextStyle {
                color: Some(colors::GRAY),
                formats: melon_assets::text::Formats::default()
                    .with(melon_assets::text::Format::Italic),
                ..TextStyle::default()
            }
        } else {
            TextStyle::colored(TEXT_COLOR)
        };
        let mut line = StyledText::default();
        match &self.colors {
            Some((value, colors)) if !self.is_draft && *value == self.value() => {
                for (c, &color) in shown.chars().zip(&colors[start..]) {
                    let mut buffer = [0; 4];
                    line.push(c.encode_utf8(&mut buffer), &TextStyle::colored(color));
                }
            }
            _ => line.push(&shown, &style),
        }
        let paint = painter.paint(TEXT_COLOR);
        let text_y = height - 12.0;
        text::draw(draw_list, &paint, &line, Self::text_x(), text_y);
        self.input.draw_cursor(
            draw_list,
            painter.glyphs(),
            (start, end),
            (Self::text_x(), text_y, input_width),
            [TEXT_COLOR[0], TEXT_COLOR[1], TEXT_COLOR[2], 1.0],
            true,
        );

        let icons = chat.tag_icons(font, height, self.mouse);
        for spot in icons.iter().filter(|spot| spot.shown) {
            let [x, y, w, h] = spot.rect;
            textures.modified.draw(draw_list, x, y, w, h);
        }

        self.draw_usage(draw_list, painter, (input_width + 4.0, height));
        self.hover_suggestions(font, size);
        if self.draw_suggestions(draw_list, painter, size) {
            return;
        }

        let (mx, my) = self.mouse;
        if let Some(tag) = chat.tag_at(font, height, mx, my) {
            // `font.split(tag.text(), 210)`.
            painter.tooltip_lines(
                draw_list,
                &text::wrap(font, &tag.tooltip(lang), 210.0),
                self.mouse,
                size,
            );
        } else if let Some(lock) = chat.lock().filter(|_| lock_spot.1) {
            let tooltip = StyledText::plain(lang.get(lock.tooltip_key()));
            painter.tooltip_lines(
                draw_list,
                &text::wrap(font, &tooltip, 210.0),
                self.mouse,
                size,
            );
        } else if chat.is_over_queue(font, lang, height, self.mouse) {
            let tooltip = StyledText::plain(lang.get("chat.queue.tooltip"));
            painter.tooltip_lines(draw_list, &[tooltip], self.mouse, size);
        } else if let Some(style) = chat.style_at(font, height, mx, my)
            && let Some(hover) = style.hover.as_deref()
        {
            let lines = match hover {
                Hover::Text(text) => text::wrap(font, text, (width / 2.0).max(200.0)),
                // `GuiGraphicsExtractor.componentHoverEffect`: with F3 + H only.
                Hover::Entity(_) if !crate::hud::item_slot::advanced_tooltips() => return,
                Hover::Entity(lines) => lines.clone(),
                Hover::Item {
                    id,
                    count,
                    components,
                } => match crate::hud::item_slot::hover_stack(id, *count, components.as_ref()) {
                    Some(stack) => crate::hud::item_slot::tooltip_lines(lang, &stack),
                    None => vec![StyledText::plain(id)],
                },
            };
            painter.tooltip_lines(draw_list, &lines, self.mouse, size);
        }
    }

    /// The usage of the command typed, above the input.
    fn draw_usage(&self, draw_list: &mut DrawList, painter: ItemPainter, size: (f32, f32)) {
        if self.suggestions.is_some() || self.usage.is_empty() {
            return;
        }
        let (width, height) = size;
        let font = painter.font;
        let usage_width = self
            .usage
            .iter()
            .map(|line| text::width(font, line))
            .fold(0.0, f32::max);
        let x = self
            .usage_start
            .map_or(0.0, |start| {
                Self::text_x() + font.text_width(&self.input.slice(0, start))
            })
            .min(Self::text_x() + (width - 4.0) - usage_width)
            .max(0.0);
        for (i, line) in self.usage.iter().enumerate() {
            let y = height - USAGE_OFFSET - 12.0 * i.nearest_as::<f32>();
            draw_list.push_fill(
                painter.white,
                x - 1.0,
                y,
                usage_width + 2.0,
                12.0,
                argb(0xD000_0000),
            );
            text::draw(draw_list, &painter.paint(colors::WHITE), line, x, y + 2.0);
        }
    }

    /// The completion list; whether a hovered entry's tooltip is drawn.
    fn draw_suggestions(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        size: (f32, f32),
    ) -> bool {
        let font = painter.font;
        let (Some((x, top, list_width, shown)), Some(list)) =
            (self.suggestion_box(font, size), &self.suggestions)
        else {
            return false;
        };
        let more_above = list.offset > 0;
        let more_below = list.matches.len() > list.offset + shown;
        let bottom = top + shown.nearest_as::<f32>() * 12.0;
        if more_above || more_below {
            draw_list.push_fill(
                painter.white,
                x,
                top - 1.0,
                list_width,
                1.0,
                argb(0xD000_0000),
            );
            draw_list.push_fill(painter.white, x, bottom, list_width, 1.0, argb(0xD000_0000));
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
            let y = top + row.nearest_as::<f32>() * 12.0;
            draw_list.push_fill(painter.white, x, y, list_width, 12.0, argb(0xD000_0000));
            let selected = index == list.selected;
            let color = if selected {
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
            hovered |= mx > x && mx < x + list_width && my > y && my < y + 12.0;
        }
        // The selected entry's tooltip while the mouse is over the list.
        let Some(tooltip) = list.matches[list.selected].1.as_ref().filter(|_| hovered) else {
            return false;
        };
        painter.tooltip_lines(draw_list, std::slice::from_ref(tooltip), self.mouse, size);
        true
    }
}
