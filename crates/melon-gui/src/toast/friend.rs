//! `FriendToast`: a friend list change, with the player's face.

use miraculix::cast::Cast;
use uuid::Uuid;

use super::{DEFAULT_WIDTH, Toast, ToastContext, ToastDraw, ToastKind, Visibility};
use crate::text::font::Font;
use crate::text::{self, StyledText};

/// `FACE_SIZE`.
const FACE_SIZE: f32 = 20.0;
/// `TEXT_LEFT_WITH_FACE`, `TEXT_LEFT_NO_FACE`.
const TEXT_LEFT_WITH_FACE: i32 = 30;
const TEXT_LEFT_NO_FACE: i32 = 7;
/// `PADDING_TOP`, `PADDING_BOTTOM`, `LINE_SPACING`.
const PADDING_TOP: i32 = 7;
const PADDING_BOTTOM: i32 = 3;
const LINE_SPACING: i32 = 11;
/// `DEFAULT_DISPLAY_TIME_MS`.
const DISPLAY_TIME_MS: f64 = 5000.0;

/// `FriendToast`.
pub struct FriendToast {
    /// Whose face it shows (`skinProfile`).
    face: Option<Uuid>,
    message: StyledText,
    /// `messageLines`; empty until laid out.
    lines: Vec<StyledText>,
    visibility: Visibility,
}

impl FriendToast {
    #[must_use]
    pub fn new(face: Option<Uuid>, message: StyledText) -> Self {
        Self {
            face,
            message,
            lines: Vec::new(),
            visibility: Visibility::Show,
        }
    }

    fn text_left(&self) -> i32 {
        if self.face.is_some() {
            TEXT_LEFT_WITH_FACE
        } else {
            TEXT_LEFT_NO_FACE
        }
    }

    /// `contentHeight`: at least two lines.
    fn content_height(&self) -> i32 {
        self.lines.len().max(2).wrapping_as::<i32>() * LINE_SPACING
    }
}

impl Toast for FriendToast {
    fn kind(&self) -> ToastKind {
        ToastKind::Notification
    }

    fn layout(&mut self, font: &Font) {
        if self.lines.is_empty() {
            let max = (DEFAULT_WIDTH - self.text_left() - 4).nearest_as::<f32>();
            self.lines = text::wrap(font, &self.message, max);
        }
    }

    fn update(&mut self, ctx: &ToastContext, fully_visible_for: i64) {
        if fully_visible_for.nearest_as::<f64>() >= DISPLAY_TIME_MS * ctx.display_time {
            self.visibility = Visibility::Hide;
        }
    }

    fn wanted_visibility(&self) -> Visibility {
        self.visibility
    }

    fn height(&self) -> i32 {
        PADDING_TOP + self.content_height() + PADDING_BOTTOM
    }

    fn draw(&self, out: &mut ToastDraw, x: f32, y: f32, _fully_visible_for: i64) {
        let (width, height) = (
            self.width().nearest_as::<f32>(),
            self.height().nearest_as::<f32>(),
        );
        out.gui
            .friends
            .toast_background
            .draw(out.list, x, y, width, height);
        if let Some(id) = self.face {
            let skin = crate::skin_cache::skin(id, out.gui);
            crate::face::draw_face(
                out.list,
                skin,
                [x + 6.0, y + 6.0],
                FACE_SIZE,
                true,
                false,
                [1.0; 4],
            );
        }
        let total = self.lines.len().wrapping_as::<i32>() * LINE_SPACING;
        let top = PADDING_TOP + (self.content_height() - total) / 2;
        let left = x + self.text_left().nearest_as::<f32>();
        let paint = super::text_paint(out.gui, [1.0; 3]);
        for (i, line) in self.lines.iter().enumerate() {
            let line_y = top + i.wrapping_as::<i32>() * LINE_SPACING;
            text::draw(out.list, &paint, line, left, y + line_y.nearest_as::<f32>());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font() -> Font {
        Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new())
    }

    #[test]
    fn two_lines_high_at_least_and_gone_after_its_time() {
        let font = font();
        let mut toast = FriendToast::new(None, StyledText::plain("Friend request sent"));
        toast.layout(&font);
        assert_eq!(toast.height(), 7 + 2 * 11 + 3);
        let ctx = ToastContext {
            font: &font,
            display_time: 2.0,
        };
        toast.update(&ctx, 9_999);
        assert_eq!(toast.wanted_visibility(), Visibility::Show);
        toast.update(&ctx, 10_000);
        assert_eq!(toast.wanted_visibility(), Visibility::Hide);
    }
}
