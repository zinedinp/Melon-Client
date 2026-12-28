//! The scroll bars of the stonecutter and the loom, by rows, and of the trades, by pixels.

use miraculix::cast::Cast;

/// A scroll bar over a list that shows `visible_rows` of its rows at a time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Scroller {
    offs: f32,
    dragging: bool,
}

impl Scroller {
    /// Rows past the ones shown: how far the list can scroll.
    pub(crate) fn offscreen_rows(entries: usize, columns: usize, visible_rows: usize) -> usize {
        entries.div_ceil(columns).saturating_sub(visible_rows)
    }

    pub(crate) fn offs(self) -> f32 {
        self.offs
    }

    pub(crate) fn is_dragging(self) -> bool {
        self.dragging
    }

    /// Back to the top, nothing grabbed.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn grab(&mut self) {
        self.dragging = true;
    }

    pub(crate) fn release(&mut self) {
        self.dragging = false;
    }

    /// The first entry shown, `(int)(offs * offscreen + 0.5) * columns`.
    pub(crate) fn start_index(self, offscreen_rows: usize, columns: usize) -> usize {
        (self.offs * offscreen_rows.nearest_as::<f32>() + 0.5).saturating_as::<usize>() * columns
    }

    /// The thumb's offset from the top of its track of `travel` pixels.
    pub(crate) fn thumb(self, travel: f32) -> f32 {
        (travel * self.offs).floor()
    }

    /// The wheel, `lines` up, over a list with `offscreen_rows` rows to scroll.
    pub(crate) fn wheel(&mut self, lines: f32, offscreen_rows: usize) {
        if offscreen_rows > 0 {
            self.offs = (self.offs - lines / offscreen_rows.nearest_as::<f32>()).clamp(0.0, 1.0);
        }
    }

    /// The thumb dragged to the mouse at `y`, on a track from `top` that is `track` tall.
    pub(crate) fn drag_to(&mut self, y: f32, top: f32, track: f32, thumb: f32) {
        self.offs = ((y - top - thumb / 2.0) / (track - thumb)).clamp(0.0, 1.0);
    }
}

/// `AbstractScrollArea` with a thumb that is always as tall: a list scrolled by pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollArea {
    /// How tall the area (and its bar) and the thumb are.
    view: f32,
    thumb: f32,
    /// `scrollAmount`.
    amount: f32,
    /// Where the mouse was last while it holds the thumb.
    held: Option<f32>,
}

impl ScrollArea {
    pub(crate) fn new(view: f32, thumb: f32) -> Self {
        Self {
            view,
            thumb,
            amount: 0.0,
            held: None,
        }
    }

    /// `maxScrollAmount` over a list `content` tall.
    fn max(self, content: f32) -> f32 {
        (content - self.view).max(0.0)
    }

    pub(crate) fn scrollable(self, content: f32) -> bool {
        self.max(content) > 0.0
    }

    /// How many whole pixels the list is moved up.
    pub(crate) fn offset(self) -> f32 {
        self.amount.trunc()
    }

    /// `setScrollAmount`.
    fn set(&mut self, amount: f32, content: f32) {
        self.amount = amount.clamp(0.0, self.max(content));
    }

    /// `refreshScrollAmount`: the list may have become shorter.
    pub(crate) fn refresh(&mut self, content: f32) {
        self.set(self.amount, content);
    }

    /// `scrollBarY`: the thumb's top, from the bar's.
    pub(crate) fn thumb_top(self, content: f32) -> f32 {
        if self.scrollable(content) {
            (self.offset() * (self.view - self.thumb) / self.max(content)).trunc()
        } else {
            0.0
        }
    }

    /// The wheel, `pixels` up.
    pub(crate) fn wheel(&mut self, pixels: f32, content: f32) {
        self.set(self.amount - pixels, content);
    }

    /// `updateScrolling`: the mouse takes the thumb at `y`.
    pub(crate) fn grab(&mut self, y: f32) {
        self.held = Some(y);
    }

    pub(crate) fn release(&mut self) {
        self.held = None;
    }

    /// `mouseDragged` to `y`, the area's top being at `top`: along with the mouse, to
    /// the ends past them.
    pub(crate) fn drag(&mut self, y: f32, top: f32, content: f32) {
        let Some(last) = self.held.replace(y) else {
            return;
        };
        if y < top {
            self.set(0.0, content);
        } else if y > top + self.view {
            self.set(self.max(content), content);
        } else {
            let scale = self.max(content).max(1.0) / (self.view - self.thumb).max(1.0);
            self.set(self.amount + (y - last) * scale, content);
        }
    }

    /// `ScrollableLayout.Container.setFocused`: scrolls what lies from `top` to
    /// `bottom` of the list into view, and `margin` more.
    pub(crate) fn reveal(&mut self, (top, bottom): (f32, f32), margin: f32, content: f32) {
        let above = top - self.offset();
        let below = bottom - self.offset() - self.view;
        if above < 0.0 {
            self.set(self.amount + above - margin, content);
        } else if below > 0.0 {
            self.set(self.amount + below + margin, content);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The trades' bar over `rows` of 20 pixels.
    fn trades(rows: u8) -> (ScrollArea, f32) {
        (ScrollArea::new(139.0, 27.0), f32::from(rows) * 20.0)
    }

    #[test]
    fn the_thumb_goes_from_the_top_to_the_bottom_of_its_bar() {
        let (mut area, content) = trades(12);
        assert_eq!(area.thumb_top(content), 0.0);
        area.wheel(-20.0, content);
        assert_eq!(area.offset(), 20.0);
        assert_eq!(area.thumb_top(content), 22.0, "20 * 112 / 101");
        area.wheel(-500.0, content);
        assert_eq!((area.offset(), area.thumb_top(content)), (101.0, 112.0));
        area.refresh(8.0 * 20.0);
        assert_eq!(area.offset(), 21.0, "a shorter list");
        area.wheel(500.0, content);
        assert_eq!(area.offset(), 0.0);
    }

    #[test]
    fn a_list_that_fits_does_not_scroll() {
        let (mut area, content) = trades(6);
        assert!(!area.scrollable(content));
        area.wheel(-20.0, content);
        assert_eq!((area.offset(), area.thumb_top(content)), (0.0, 0.0));
        assert!(area.scrollable(140.0), "7 trades are a pixel too many");
    }

    #[test]
    fn the_thumb_follows_the_mouse_that_holds_it() {
        let (mut area, content) = trades(12);
        area.drag(80.0, 18.0, content);
        assert_eq!(area.offset(), 0.0, "not held");
        area.grab(30.0);
        area.drag(86.0, 18.0, content);
        assert_eq!(area.offset(), 50.0, "half the way");
        area.drag(158.0, 18.0, content);
        assert_eq!(area.offset(), 101.0);
        area.drag(17.0, 18.0, content);
        assert_eq!(area.offset(), 0.0);
        area.release();
        area.drag(100.0, 18.0, content);
        assert_eq!(area.offset(), 0.0);
    }

    #[test]
    fn what_the_keys_reach_scrolls_into_view_with_a_row_to_spare() {
        let (mut area, content) = trades(12);
        area.reveal((100.0, 120.0), 20.0, content);
        assert_eq!(area.offset(), 0.0, "in view");
        area.reveal((140.0, 160.0), 20.0, content);
        assert_eq!(area.offset(), 41.0);
        area.reveal((20.0, 40.0), 20.0, content);
        assert_eq!(area.offset(), 0.0);
    }

    #[test]
    fn rows_past_the_visible_ones_round_up() {
        assert_eq!(Scroller::offscreen_rows(12, 4, 3), 0);
        assert_eq!(Scroller::offscreen_rows(13, 4, 3), 1);
        assert_eq!(Scroller::offscreen_rows(2, 4, 3), 0);
    }

    #[test]
    fn the_wheel_moves_a_row_at_a_time_and_stops_at_the_ends() {
        let mut bar = Scroller::default();
        bar.wheel(-1.0, 4);
        assert_eq!(bar.start_index(4, 4), 4);
        bar.wheel(-10.0, 4);
        assert_eq!(bar.start_index(4, 4), 16);
        bar.wheel(100.0, 4);
        assert_eq!(bar.start_index(4, 4), 0);
        bar.wheel(-1.0, 0);
        assert_eq!(bar.offs(), 0.0);
    }

    #[test]
    fn dragging_centres_the_thumb_on_the_mouse() {
        let mut bar = Scroller::default();
        bar.drag_to(14.0 + 7.5, 14.0, 54.0, 15.0);
        assert_eq!(bar.offs(), 0.0);
        bar.drag_to(14.0 + 54.0 - 7.5, 14.0, 54.0, 15.0);
        assert_eq!(bar.offs(), 1.0);
        bar.drag_to(500.0, 14.0, 54.0, 15.0);
        assert_eq!(bar.offs(), 1.0);
        assert_eq!(bar.thumb(41.0), 41.0);
    }
}
