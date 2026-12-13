//! `AbstractContainerScreen.extractCarriedItem` while the keys lead: the carried
//! stack beside the focused widget, gliding there instead of jumping.

use crate::widgets::Rect;
use std::time::Instant;

/// `KEYBOARD_CARRIED_ITEM_OFFSET`: right of and above the widget's corner.
const OFFSET: f32 = 2.0;
/// `KEYBOARD_CARRIED_ITEM_SMOOTHING_MS`.
const SMOOTHING_MS: f32 = 50.0;

/// Where the carried stack is on its way to the focus (`carriedItemAnim*`).
#[derive(Debug, Default)]
pub struct CarriedAnim {
    /// `carriedItemAnimX`/`Y` and `carriedItemAnimTime`; `None` until it starts.
    at: Option<((f32, f32), Instant)>,
}

impl CarriedAnim {
    /// The stack's top left for this frame: on its way to `widget`'s corner, two
    /// pixels right and up; `None` (and the glide forgotten) without a widget,
    /// where the stack is at the mouse.
    pub fn update(&mut self, widget: Option<Rect>, now: Instant) -> Option<(f32, f32)> {
        let Some(widget) = widget else {
            self.at = None;
            return None;
        };
        let target = (widget.x + OFFSET, widget.y - OFFSET);
        let at = match self.at {
            Some(((x, y), then)) => {
                let elapsed = now.saturating_duration_since(then).as_secs_f32() * 1000.0;
                let t = 1.0 - (-elapsed / SMOOTHING_MS).exp();
                (x + (target.0 - x) * t, y + (target.1 - y) * t)
            }
            None => target,
        };
        self.at = Some((at, now));
        Some((at.0.round(), at.1.round()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_stack_starts_beside_the_focus_and_glides_to_the_next() {
        let start = Instant::now();
        let mut anim = CarriedAnim::default();
        let first = Rect::new(10.0, 20.0, 18.0, 18.0);
        assert_eq!(anim.update(Some(first), start), Some((12.0, 18.0)));
        let next = Rect::new(28.0, 20.0, 18.0, 18.0);
        let (x, y) = anim
            .update(Some(next), start + Duration::from_millis(16))
            .unwrap();
        assert!(x > 12.0 && x < 30.0, "on its way: {x}");
        assert_eq!(y, 18.0);
        let settled = anim.update(Some(next), start + Duration::from_millis(1000));
        assert_eq!(settled, Some((30.0, 18.0)));
        assert_eq!(anim.update(None, start), None, "the mouse leads");
        assert_eq!(
            anim.update(Some(first), start),
            Some((12.0, 18.0)),
            "a new start jumps"
        );
    }
}
