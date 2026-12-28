//! Drawing the chat input.

use super::{
    Chat, ChatInput, ChatSettings, CursorKind, DrawList, Hover, ItemPainter, Lang, OverlayContext,
    Place, StyledText, TextStyle, colors, text,
};
use crate::overlay::OverlayTextures;
use crate::overlay::chat::sprites::LOCK_SIZE;
use crate::overlay::widgets::{ButtonState, WidgetTextures};
use crate::widgets::Rect;

/// Room right of the input for Melon's signing lock: the lock and 2 pixels on each side.
const LOCK_ROOM: f32 = 2.0 + LOCK_SIZE[0];

/// `InBedChatScreen.leaveBedButton`'s bounds.
fn leave_bed_button((width, height): (f32, f32)) -> Rect {
    Rect::new((width / 2.0).floor() - 100.0, height - 40.0, 200.0, 20.0)
}

impl ChatInput {
    /// Whether the mouse is on the in-bed chat's Leave Bed.
    pub(super) fn over_leave_bed(&self, size: (f32, f32)) -> bool {
        self.place == Place::Bed
            && leave_bed_button(size).contains(self.line.mouse.0, self.line.mouse.1)
    }

    fn draw_leave_bed(
        &self,
        draw_list: &mut DrawList,
        (painter, widgets): (ItemPainter, &WidgetTextures),
        lang: &Lang,
        size: (f32, f32),
    ) {
        let state = if self.over_leave_bed(size) {
            ButtonState::Hovered
        } else {
            ButtonState::Normal
        };
        let label = lang.get("multiplayer.stopSleeping");
        widgets.draw_button(draw_list, painter, leave_bed_button(size), label, state);
    }

    /// `ChatScreen.input`'s box.
    pub(super) const fn field((width, height): (f32, f32)) -> Rect {
        Rect::new(4.0, height - 12.0, width - 4.0, 12.0)
    }

    /// What the mouse is over asks for: text that does something, the input or the
    /// completion list, the last drawn on top.
    pub(super) fn cursor_at(&self, ctx: &OverlayContext) -> CursorKind {
        let (font, size, mouse) = (ctx.font, ctx.size, self.line.mouse);
        if self.line.over_suggestions(font, Self::field(size)) {
            return CursorKind::Pointer;
        }
        if self.over_leave_bed(size) {
            return CursorKind::Pointer;
        }
        if Self::field(size).contains(mouse.0, mouse.1) {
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
        let (mx, my) = self.line.mouse;
        let hovered = (x..x + lock_width).contains(&mx) && (y..y + lock_height).contains(&my);
        ((x, y), hovered)
    }

    /// `extractRenderState`.
    pub(super) fn draw_screen(
        &mut self,
        draw_list: &mut DrawList,
        (painter, textures): (ItemPainter, OverlayTextures),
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
            self.draw_leave_bed(draw_list, (painter, textures.widgets), lang, size);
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
            textures.chat.draw_lock(draw_list, lock, x, y);
        }
        let field = Self::field(size);
        let text_field = Rect {
            w: input_width,
            ..field
        };
        let draft = TextStyle {
            color: Some(colors::GRAY),
            formats: melon_assets::text::Formats::default()
                .with(melon_assets::text::Format::Italic),
            ..TextStyle::default()
        };
        let plain = self.is_draft.then_some(&draft);
        self.line
            .draw_text(draw_list, painter, text_field, plain, true);

        let icons = chat.tag_icons(font, height, self.line.mouse);
        for spot in icons.iter().filter(|spot| spot.shown) {
            let [x, y, w, h] = spot.rect;
            textures.chat.modified.draw(draw_list, x, y, w, h);
        }

        self.line.draw_usage(draw_list, painter, text_field);
        if self.line.draw_suggestions(draw_list, painter, field, size) {
            return;
        }

        let (mx, my) = self.line.mouse;
        if let Some(tag) = chat.tag_at(font, height, mx, my) {
            // `font.split(tag.text(), 210)`.
            painter.tooltip_lines(
                draw_list,
                &text::wrap(font, &tag.tooltip(lang), 210.0),
                self.line.mouse,
                size,
            );
        } else if let Some(lock) = chat.lock().filter(|_| lock_spot.1) {
            let tooltip = StyledText::plain(lang.get(lock.tooltip_key()));
            painter.tooltip_lines(
                draw_list,
                &text::wrap(font, &tooltip, 210.0),
                self.line.mouse,
                size,
            );
        } else if chat.is_over_queue(font, lang, height, self.line.mouse) {
            let tooltip = StyledText::plain(lang.get("chat.queue.tooltip"));
            painter.tooltip_lines(draw_list, &[tooltip], self.line.mouse, size);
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
            painter.tooltip_lines(draw_list, &lines, self.line.mouse, size);
        }
    }
}
