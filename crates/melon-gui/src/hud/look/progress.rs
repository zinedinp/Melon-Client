//! `progress`: a bar filled from the left, its text centred on it.

use crate::hud::item_slot::ItemPainter;
use crate::text::font::Font;
use crate::text::{self, StyledText, colors};
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;
use melon_protocol::component::Component;

pub(super) const HEIGHT: f32 = 12.0;
/// The narrowest bar.
const MIN_WIDTH: f32 = 80.0;
/// The fill without a `color`: the experience bar's green.
const FILL: u32 = 0xFF80_FF20;
const BACKGROUND: u32 = 0xFF20_2020;
const FRAME: u32 = 0xFF55_5555;

pub(super) struct Bar {
    fraction: f32,
    text: Option<(StyledText, f32)>,
    color: u32,
}

impl Bar {
    pub(super) fn new(fraction: f32, text: Option<&Component>, color: Option<u32>, lang: &Lang, font: &Font) -> Self {
        let text = text.map(|component| {
            let text = StyledText::from_component(component, lang);
            let width = text::width(font, &text);
            (text, width)
        });
        Self { fraction: fraction.clamp(0.0, 1.0), text, color: color.unwrap_or(FILL) }
    }

    pub(super) fn width(&self) -> f32 {
        self.text.as_ref().map_or(MIN_WIDTH, |(_, width)| (width + 8.0).max(MIN_WIDTH))
    }

    pub(super) fn draw(&self, draw_list: &mut DrawList, painter: ItemPainter, (x, y): (f32, f32)) {
        let width = self.width();
        let white = painter.white;
        draw_list.push_fill(white, x, y, width, HEIGHT, argb(FRAME));
        draw_list.push_fill(white, x + 1.0, y + 1.0, width - 2.0, HEIGHT - 2.0, argb(BACKGROUND));
        let filled = ((width - 2.0) * self.fraction).round();
        if filled > 0.0 {
            draw_list.push_fill(white, x + 1.0, y + 1.0, filled, HEIGHT - 2.0, argb(self.color));
        }
        if let Some((text, text_width)) = &self.text {
            let text_x = x + ((width - text_width) / 2.0).floor();
            text::draw(draw_list, &painter.paint(colors::WHITE), text, text_x, y + 2.0);
        }
    }
}
