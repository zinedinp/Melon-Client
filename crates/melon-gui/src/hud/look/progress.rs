//! `progress`: the bundle tooltip's fullness bar, its text centred on it.

use crate::hud::item_slot::ItemPainter;
use crate::text::font::Font;
use crate::text::{self, StyledText, colors};
use crate::widgets::bundle::{self, BAR_WIDTH, BundleSprites, Fill};
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;
use melon_protocol::component::Component;

pub(super) const HEIGHT: f32 = bundle::BAR_HEIGHT;
/// Room on both sides of the text before the bar grows past vanilla's width.
const TEXT_MARGIN: f32 = 8.0;

pub(super) struct Bar {
    fraction: f32,
    text: Option<(StyledText, f32)>,
    fill: Fill,
}

impl Bar {
    pub(super) fn new(
        fraction: f32,
        text: Option<&Component>,
        color: Option<u32>,
        lang: &Lang,
        font: &Font,
    ) -> Self {
        let text = text.map(|component| {
            let text = StyledText::from_component(component, lang);
            let width = text::width(font, &text);
            (text, width)
        });
        Self {
            fraction: fraction.clamp(0.0, 1.0),
            text,
            fill: color.map_or(Fill::Bundle, |color| Fill::Color(argb(color))),
        }
    }

    pub(super) fn width(&self) -> f32 {
        self.text
            .as_ref()
            .map_or(BAR_WIDTH, |(_, width)| (width + TEXT_MARGIN).max(BAR_WIDTH))
    }

    pub(super) fn draw(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        sprites: &BundleSprites,
        (x, y): (f32, f32),
    ) {
        bundle::progress_bar(
            draw_list,
            sprites,
            &painter.paint(colors::WHITE),
            [x, y, self.width()],
            self.fraction,
            self.fill,
            self.text.as_ref().map(|(text, width)| (text, *width)),
        );
    }
}
