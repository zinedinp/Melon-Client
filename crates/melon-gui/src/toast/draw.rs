//! What toasts read and draw with.

use crate::assets::GuiAssets;
use crate::hud::item_slot::ItemPainter;
use crate::text::TextPaint;
use crate::text::font::Font;
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;

/// What a toast's [`Toast::update`](super::Toast::update) reads.
pub struct ToastContext<'a> {
    /// The GUI font, for laying text out.
    pub font: &'a Font,
    /// `Options.notificationDisplayTime`: display times are multiplied by it.
    pub display_time: f64,
}

/// `GuiGraphics.text(..., false)`: `color` where the text has none, no shadow.
#[must_use]
pub fn text_paint(gui: &GuiAssets, color: [f32; 3]) -> TextPaint<'_> {
    TextPaint {
        color,
        shadow: false,
        ..TextPaint::new(&gui.font, &gui.font_textures, gui.white)
    }
}

/// Where a toast draws itself.
pub struct ToastDraw<'a> {
    pub list: &'a mut DrawList,
    pub gui: &'a GuiAssets,
    pub lang: &'a Lang,
    /// The item icons; `None` outside a world.
    pub items: Option<ItemPainter<'a>>,
}

impl ToastDraw<'_> {
    /// `GuiGraphics.fill` from `(x0, y0)` to `(x1, y1)`, ARGB.
    pub fn fill(&mut self, [x0, y0, x1, y1]: [f32; 4], argb: u32) {
        let (left, right) = (x0.min(x1), x0.max(x1));
        let (top, bottom) = (y0.min(y1), y0.max(y1));
        let color = melon_core::math::argb(argb);
        self.list
            .push_fill(self.gui.white, left, top, right - left, bottom - top, color);
    }
}
