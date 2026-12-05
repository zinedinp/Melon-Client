//! The chat's size and scrolling (`ChatComponent.getWidth`, `getHeight`, `scrollChat`).

use super::Chat;
use miraculix::cast::Cast;

impl Chat {
    pub(crate) fn reset_scroll(&mut self) {
        self.scroll = 0;
        self.new_since_scroll = false;
    }

    /// `scrollChat`: positive scrolls back in time.
    pub(crate) fn scroll_by(&mut self, lines: i32) {
        let max =
            self.lines.len().wrapping_as::<i32>() - self.lines_per_page(true).wrapping_as::<i32>();
        let pos = (self.scroll.wrapping_as::<i32>() + lines).min(max).max(0);
        self.scroll = pos.wrapping_as::<usize>();
        if pos == 0 {
            self.new_since_scroll = false;
        }
    }

    pub(super) fn scale(&self) -> f32 {
        self.settings.scale.nearest_as::<f32>()
    }

    /// `getWidth`: 40 to 320 pixels.
    pub(super) fn width(&self) -> f32 {
        (self.settings.width * 280.0 + 40.0)
            .floor()
            .nearest_as::<f32>()
    }

    /// `getHeight`: 20 to 180 pixels.
    pub(super) fn height(&self, focused: bool) -> f32 {
        let pct = if focused {
            self.settings.height_focused
        } else {
            self.settings.height_unfocused
        };
        (pct * 160.0 + 20.0).floor().nearest_as::<f32>()
    }

    pub(super) fn max_line_width(&self) -> f32 {
        let scale = self.scale();
        if scale <= 0.0 {
            return self.width();
        }
        (self.width() / scale).floor()
    }

    pub(super) fn line_height(&self) -> f32 {
        ((9.0 * (self.settings.line_spacing + 1.0)).saturating_as::<i32>()).nearest_as::<f32>()
    }

    pub(crate) fn lines_per_page(&self, focused: bool) -> usize {
        (self.height(focused) / self.line_height())
            .max(1.0)
            .saturating_as::<usize>()
    }
}
