//! An `ObjectSelectionList` whose entries have heights of their own (`addEntry(entry, height)`):
//! the Realms main screen's notification rows are taller than its realms.

use std::time::{Duration, Instant};

use miraculix::cast::Cast;

use crate::screen::CursorKind;
use crate::widgets::{Rect, Ui};

/// `AbstractScrollArea.SCROLLBAR_WIDTH`.
const SCROLLBAR_W: f32 = 6.0;
/// `AbstractSelectionList.extractItem`: `-1` focused, `-8355712` otherwise and for the hovered
/// entry.
const OUTLINE_FOCUSED: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const OUTLINE_GRAY: [f32; 4] = [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 1.0];
/// A second click on the same row within this long is a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(250);

/// What a click on the list did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowClick {
    /// Missed the rows.
    None,
    /// Grabbed the scrollbar.
    Scrollbar,
    /// Hit a row (not selected yet: the screen decides); `double` on the second click.
    Row { index: usize, double: bool },
}

/// `AbstractSelectionList` with entries of any height.
#[derive(Debug, Default)]
pub struct RowList {
    /// `getRowWidth()`.
    row_w: f32,
    /// `defaultEntryHeight`: half of it is a scroll step.
    default_h: f32,
    heights: Vec<f32>,
    /// The viewport, and the width the rows are centred in.
    top: f32,
    bottom: f32,
    width: f32,
    scroll: f32,
    scrollbar_drag: Option<f32>,
    selected: Option<usize>,
    focused: bool,
    last_click: Option<(usize, Instant)>,
    mouse: (f32, f32),
    /// `extractListBackground` and `extractListSeparators` overridden to draw nothing.
    bare: bool,
}

impl RowList {
    /// A list of rows `row_w` wide, `default_h` the height its scroll step derives from.
    #[must_use]
    pub fn new(row_w: f32, default_h: f32) -> Self {
        Self {
            row_w,
            default_h,
            ..Self::default()
        }
    }

    /// The list without its background and separators (`RealmsPlayersTab`'s list).
    #[must_use]
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    /// `updateSizeAndPosition(width, height, y)`.
    pub fn set_bounds(&mut self, top: f32, bottom: f32, width: f32) {
        self.top = top;
        self.bottom = bottom;
        self.width = width;
        self.clamp_scroll();
    }

    /// `replaceEntries` / `addEntry(entry, height)`: the rows' heights, in order. The selection
    /// is kept if still in range.
    pub fn set_heights(&mut self, heights: Vec<f32>) {
        self.heights = heights;
        if self
            .selected
            .is_some_and(|index| index >= self.heights.len())
        {
            self.selected = None;
        }
        self.clamp_scroll();
    }

    /// The number of rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.heights.len()
    }

    /// Whether there are no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    /// `getSelected()`.
    #[must_use]
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// `setSelected`.
    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index.filter(|index| *index < self.heights.len());
    }

    /// The list lost the keyboard focus.
    pub fn blur(&mut self) {
        self.focused = false;
    }

    /// `getRowWidth()`.
    #[must_use]
    pub fn row_width(&self) -> f32 {
        self.row_w
    }

    /// `getRowLeft()`.
    #[must_use]
    pub fn row_left(&self) -> f32 {
        (self.width / 2.0).floor() - (self.row_w / 2.0).floor()
    }

    /// `contentHeight()`: the rows and 4.
    fn content_height(&self) -> f32 {
        self.heights.iter().sum::<f32>() + 4.0
    }

    fn viewport_height(&self) -> f32 {
        self.bottom - self.top
    }

    /// `maxScrollAmount()`.
    #[must_use]
    pub fn max_scroll(&self) -> f32 {
        (self.content_height() - self.viewport_height()).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    /// `setScrollAmount`, clamped.
    pub fn set_scroll(&mut self, scroll: f32) {
        self.scroll = scroll;
        self.clamp_scroll();
    }

    /// `scrollAmount()`.
    #[must_use]
    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    /// Row `index`'s area: `repositionEntries` stacks them from `getY() + 2`.
    #[must_use]
    pub fn row_rect(&self, index: usize) -> Rect {
        let above: f32 = self.heights.iter().take(index).sum();
        let h = self.heights.get(index).copied().unwrap_or(0.0);
        let y = self.top + 2.0 - self.scroll.trunc() + above;
        Rect::new(self.row_left(), y, self.row_w, h)
    }

    /// `getEntryAtPosition`, inside the viewport.
    #[must_use]
    pub fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if y < self.top || y >= self.bottom {
            return None;
        }
        (0..self.heights.len()).find(|index| self.row_rect(*index).contains(x, y))
    }

    /// `scrollToEntry`: the row brought into view.
    pub fn scroll_to(&mut self, index: usize) {
        let rect = self.row_rect(index);
        let top = rect.y - self.top - 4.0;
        if top < 0.0 {
            self.scroll += top;
        }
        let bottom = self.bottom - rect.bottom() - 4.0;
        if bottom < 0.0 {
            self.scroll -= bottom;
        }
        self.clamp_scroll();
    }

    fn scrollbar_x(&self) -> f32 {
        self.row_left() + self.row_w + SCROLLBAR_W + 2.0
    }

    fn scroller_height(&self) -> f32 {
        let viewport = self.viewport_height();
        ((viewport * viewport) / self.content_height())
            .trunc()
            .clamp(32.0, (viewport - 8.0).max(32.0))
    }

    fn scroller_y(&self) -> f32 {
        let max_scroll = self.max_scroll();
        if max_scroll <= 0.0 {
            return self.top;
        }
        let travel = self.viewport_height() - self.scroller_height();
        self.top + (self.scroll.trunc() * travel / max_scroll).trunc().max(0.0)
    }

    fn over_scrollbar(&self, x: f32, y: f32) -> bool {
        if self.max_scroll() <= 0.0 {
            return false;
        }
        let scrollbar_x = self.scrollbar_x();
        x >= scrollbar_x && x <= scrollbar_x + SCROLLBAR_W && y >= self.top && y < self.bottom
    }

    /// The mouse moved: hover, and a scrollbar drag.
    pub fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        let Some(last_y) = self.scrollbar_drag else {
            return;
        };
        let max_scroll = self.max_scroll();
        if max_scroll > 0.0 {
            if y < self.top {
                self.scroll = 0.0;
            } else if y > self.bottom {
                self.scroll = max_scroll;
            } else {
                let scale = (max_scroll
                    / (self.viewport_height() - self.scroller_height()).max(1.0))
                .max(1.0);
                self.scroll = (self.scroll + (y - last_y) * scale).clamp(0.0, max_scroll);
            }
        }
        self.scrollbar_drag = Some(y);
    }

    /// The row under the mouse.
    #[must_use]
    pub fn hovered(&self) -> Option<usize> {
        self.row_at(self.mouse.0, self.mouse.1)
    }

    /// Where the mouse is.
    #[must_use]
    pub fn mouse(&self) -> (f32, f32) {
        self.mouse
    }

    /// `onRelease`.
    pub fn on_mouse_up(&mut self) {
        self.scrollbar_drag = None;
    }

    /// `AbstractScrollArea.defaultSettings(defaultEntryHeight / 2)`.
    pub fn on_scroll(&mut self, delta: f32) {
        self.scroll = (self.scroll - delta * self.default_h / 2.0).clamp(0.0, self.max_scroll());
    }

    /// A click on the list.
    pub fn on_click(&mut self, x: f32, y: f32) -> RowClick {
        if self.over_scrollbar(x, y) {
            self.scrollbar_drag = Some(y);
            return RowClick::Scrollbar;
        }
        let Some(index) = self.row_at(x, y) else {
            self.focused = false;
            return RowClick::None;
        };
        let now = Instant::now();
        let double = self
            .last_click
            .is_some_and(|(row, at)| row == index && now.duration_since(at) < DOUBLE_CLICK);
        self.last_click = Some((index, now));
        self.focused = true;
        RowClick::Row { index, double }
    }

    /// Up and Down: the selection moved among the rows `selectable` lets be selected, kept in
    /// view. Whether it moved.
    pub fn move_selection(&mut self, delta: isize, selectable: impl Fn(usize) -> bool) -> bool {
        let len = self.heights.len().wrapping_as::<isize>();
        if len == 0 {
            return false;
        }
        let mut index = match self.selected {
            Some(index) => index.wrapping_as::<isize>(),
            None if delta > 0 => -1,
            None => len,
        };
        loop {
            index += delta.signum();
            if index < 0 || index >= len {
                return false;
            }
            let row = index.wrapping_as::<usize>();
            if selectable(row) {
                self.selected = Some(row);
                self.focused = true;
                self.scroll_to(row);
                return true;
            }
        }
    }

    /// The cursor over the scrollbar.
    #[must_use]
    pub fn cursor(&self) -> Option<CursorKind> {
        if self.scrollbar_drag.is_some() {
            Some(CursorKind::ResizeNs)
        } else if self.over_scrollbar(self.mouse.0, self.mouse.1) {
            Some(CursorKind::Pointer)
        } else {
            None
        }
    }

    /// `extractWidgetRenderState`: the list background, the visible rows clipped with their
    /// selection or hover outline (where `outlined` allows), and the scrollbar.
    /// `draw_row(ui, index, rect, hovered)`.
    pub fn draw(
        &self,
        ui: &mut Ui,
        outlined: impl Fn(usize) -> bool,
        mut draw_row: impl FnMut(&mut Ui, usize, Rect, bool),
    ) {
        if !self.bare {
            ui.list_background(self.top, self.bottom);
        }
        ui.clip(Rect::new(0.0, self.top, ui.width, self.viewport_height()));
        let hovered = self.hovered();
        for index in 0..self.heights.len() {
            let rect = self.row_rect(index);
            if rect.bottom() < self.top || rect.y > self.bottom {
                continue;
            }
            let outline = if self.selected == Some(index) {
                Some(if self.focused {
                    OUTLINE_FOCUSED
                } else {
                    OUTLINE_GRAY
                })
            } else if hovered == Some(index) {
                Some(OUTLINE_GRAY)
            } else {
                None
            };
            if let Some(outline) = outline.filter(|_| outlined(index)) {
                ui.fill(rect, outline);
                ui.fill(
                    Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0),
                    [0.0, 0.0, 0.0, 1.0],
                );
            }
            draw_row(ui, index, rect, hovered == Some(index));
        }
        ui.unclip();
        if self.max_scroll() > 0.0 {
            let x = self.scrollbar_x();
            let assets = ui.assets;
            assets.scroller_background.draw(
                ui.draw_list,
                x,
                self.top,
                SCROLLBAR_W,
                self.viewport_height(),
            );
            assets.scroller.draw(
                ui.draw_list,
                x,
                self.scroller_y(),
                SCROLLBAR_W,
                self.scroller_height(),
            );
        }
    }
}

/// `entry.getContentX()` and friends: the row less 2 on each side.
#[must_use]
pub fn content(rect: Rect) -> Rect {
    Rect::new(rect.x + 2.0, rect.y + 2.0, rect.w - 4.0, rect.h - 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> RowList {
        let mut list = RowList::new(300.0, 36.0);
        list.set_bounds(44.0, 144.0, 400.0);
        list.set_heights(vec![60.0, 36.0, 36.0]);
        list
    }

    #[test]
    fn rows_stack_with_their_own_heights() {
        let list = list();
        assert_eq!(list.row_left(), 50.0);
        assert_eq!(list.row_rect(0), Rect::new(50.0, 46.0, 300.0, 60.0));
        assert_eq!(list.row_rect(1).y, 106.0);
        assert_eq!(list.row_rect(2).y, 142.0);
        assert_eq!(list.row_at(100.0, 105.0), Some(0));
        assert_eq!(list.row_at(100.0, 106.0), Some(1));
        assert_eq!(list.row_at(10.0, 106.0), None);
        assert_eq!(list.row_at(100.0, 150.0), None, "below the viewport");
        assert_eq!(list.max_scroll(), 36.0 + 60.0 + 36.0 + 4.0 - 100.0);
        assert_eq!(
            content(list.row_rect(1)),
            Rect::new(52.0, 108.0, 296.0, 32.0)
        );
    }

    #[test]
    fn selection_skips_rows_that_cannot_be_selected() {
        let mut list = list();
        assert!(list.move_selection(1, |index| index != 0));
        assert_eq!(list.selected(), Some(1));
        assert!(list.move_selection(1, |_| true));
        assert_eq!(list.selected(), Some(2));
        // Scrolled into view as far as the list goes.
        assert_eq!(list.scroll(), list.max_scroll());
        assert!(list.row_rect(2).bottom() <= 144.0);
        assert!(!list.move_selection(1, |_| true));
        assert!(!list.move_selection(-1, |index| index == 2));
        list.set_heights(vec![36.0]);
        assert_eq!(list.selected(), None, "out of range now");
    }

    #[test]
    fn clicks_report_double_clicks_without_selecting() {
        let mut list = list();
        assert_eq!(
            list.on_click(100.0, 50.0),
            RowClick::Row {
                index: 0,
                double: false
            }
        );
        assert_eq!(
            list.on_click(100.0, 50.0),
            RowClick::Row {
                index: 0,
                double: true
            }
        );
        assert_eq!(list.selected(), None);
        assert_eq!(list.on_click(10.0, 50.0), RowClick::None);
    }
}
