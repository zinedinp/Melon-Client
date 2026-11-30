//! A progress bar as vanilla's `LoadingOverlay` draws it: a white frame
//! filled from the left.

use crate::widgets::{Rect, Ui};

const WHITE: [f32; 4] = [1.0; 4];

/// Draws a bar over `rect`, `fraction` (`0..=1`) of it filled.
pub fn draw(ui: &mut Ui, rect: Rect, fraction: f32) {
    let Rect { x, y, w, h } = rect;
    ui.fill(Rect::new(x, y, w, 1.0), WHITE);
    ui.fill(Rect::new(x, y + h - 1.0, w, 1.0), WHITE);
    ui.fill(Rect::new(x, y, 1.0, h), WHITE);
    ui.fill(Rect::new(x + w - 1.0, y, 1.0, h), WHITE);
    let inner = (w - 4.0) * fraction.clamp(0.0, 1.0);
    ui.fill(Rect::new(x + 2.0, y + 2.0, inner.ceil(), h - 4.0), WHITE);
}
