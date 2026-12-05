//! `ScrollableLayout`'s container: a vertical `AbstractScrollArea` over content
//! of any height, its scroll bar at the right edge.

use miraculix::cast::Cast;

use crate::screen::CursorKind;
use crate::widgets::{Rect, Ui};

/// `AbstractScrollArea.SCROLLBAR_WIDTH`.
pub(super) const SCROLLBAR_W: f32 = 6.0;
/// `AbstractScrollArea.defaultSettings(10)`: pixels per wheel notch.
const SCROLL_RATE: f32 = 10.0;

#[derive(Debug, Default)]
pub(super) struct ScrollArea {
    area: Rect,
    content_height: f32,
    scroll: f32,
    /// The last mouse y while the scroller is dragged.
    drag: Option<f32>,
    mouse: (f32, f32),
}

impl ScrollArea {
    /// The area shown and the height of what is in it.
    pub(super) fn set(&mut self, area: Rect, content_height: f32) {
        self.area = area;
        self.content_height = content_height;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    pub(super) fn area(&self) -> Rect {
        self.area
    }

    /// `scrollAmount`, in whole pixels as the content is placed.
    pub(super) fn offset(&self) -> f32 {
        self.scroll.trunc()
    }

    /// `maxScrollAmount`.
    fn max_scroll(&self) -> f32 {
        (self.content_height - self.area.h).max(0.0)
    }

    /// `scrollbarVisible`.
    fn scrollable(&self) -> bool {
        self.content_height > self.area.h
    }

    fn scrollbar_x(&self) -> f32 {
        self.area.right() - SCROLLBAR_W
    }

    /// `scrollerHeight`.
    fn scroller_height(&self) -> f32 {
        let h = self.area.h;
        ((h * h) / self.content_height)
            .trunc()
            .clamp(32.0, (h - 8.0).max(32.0))
    }

    /// `scrollBarY`.
    fn scroller_y(&self) -> f32 {
        let max = self.max_scroll();
        if max <= 0.0 {
            return self.area.y;
        }
        let travel = self.area.h - self.scroller_height();
        self.area.y + (self.offset() * travel / max).trunc().max(0.0)
    }

    /// `isOverScrollbar`.
    fn over_scrollbar(&self, x: f32, y: f32) -> bool {
        self.scrollable()
            && x >= self.scrollbar_x()
            && x <= self.area.right()
            && y >= self.area.y
            && y < self.area.bottom()
    }

    /// The mouse moved: follows a drag of the scroller.
    pub(super) fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        let Some(last) = self.drag else {
            return;
        };
        let max = self.max_scroll();
        if y < self.area.y {
            self.scroll = 0.0;
        } else if y > self.area.bottom() {
            self.scroll = max;
        } else {
            let scale = (max / (self.area.h - self.scroller_height()).max(1.0)).max(1.0);
            self.scroll = (self.scroll + (y - last) * scale).clamp(0.0, max);
        }
        self.drag = Some(y);
    }

    /// A click: whether it grabbed the scroller.
    pub(super) fn on_click(&mut self, x: f32, y: f32) -> bool {
        if self.over_scrollbar(x, y) {
            self.drag = Some(y);
            return true;
        }
        false
    }

    pub(super) fn on_mouse_up(&mut self) {
        self.drag = None;
    }

    /// `mouseScrolled`: only over the area.
    pub(super) fn on_scroll(&mut self, delta: f32) {
        if self.area.contains(self.mouse.0, self.mouse.1) && self.scrollable() {
            self.scroll = (self.scroll - delta * SCROLL_RATE).clamp(0.0, self.max_scroll());
        }
    }

    pub(super) fn cursor(&self) -> Option<CursorKind> {
        if self.drag.is_some() {
            Some(CursorKind::ResizeNs)
        } else if self.over_scrollbar(self.mouse.0, self.mouse.1) {
            Some(CursorKind::Pointer)
        } else {
            None
        }
    }

    /// `extractScrollbar`, while there is something to scroll.
    pub(super) fn draw_scrollbar(&self, ui: &mut Ui) {
        if !self.scrollable() {
            return;
        }
        let x = self.scrollbar_x();
        let assets = ui.assets;
        assets
            .scroller_background
            .draw(ui.draw_list, x, self.area.y, SCROLLBAR_W, self.area.h);
        assets.scroller.draw(
            ui.draw_list,
            x,
            self.scroller_y(),
            SCROLLBAR_W,
            self.scroller_height(),
        );
    }

    /// Whether `y` (content-relative, `h` high) shows at all.
    pub(super) fn shows(&self, y: f32, h: f32) -> bool {
        let top = self.area.y + y - self.offset();
        top + h > self.area.y && top < self.area.bottom()
    }
}

/// Lines of text `count` high in pixels (`9` each).
pub(super) fn lines_height(count: usize) -> f32 {
    count.nearest_as::<f32>() * 9.0
}
