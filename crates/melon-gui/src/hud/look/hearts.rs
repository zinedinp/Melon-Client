//! `hearts`: health as the HUD draws it, half hearts included; past ten
//! hearts one heart and the numbers.

use crate::hud::bars::hearts::{HeartKind, Sprites};
use crate::hud::item_slot::ItemPainter;
use crate::text::font::Font;
use crate::text::{self, StyledText, colors};
use melon_base::gfx::quad::DrawList;
use miraculix::cast::Cast;

pub(super) const HEIGHT: f32 = 9.0;
/// A heart sprite's size.
const ICON: f32 = 9.0;
/// Hearts sit 8 apart, overlapping by one pixel, as in the HUD.
const STEP: f32 = 8.0;
/// Most hearts drawn one by one.
const MAX_ROW: u32 = 10;

pub(super) enum Hearts {
    /// Halves filled, containers.
    Row { halves: u32, containers: u32 },
    /// One heart, then `value / max`.
    Number { text: StyledText, width: f32 },
}

impl Hearts {
    pub(super) fn new(value: f32, max: f32, font: &Font) -> Self {
        let max = max.max(value).max(0.0);
        let containers = (max / 2.0).ceil().saturating_as::<u32>();
        if containers <= MAX_ROW {
            return Self::Row {
                halves: value.max(0.0).ceil().saturating_as(),
                containers,
            };
        }
        let text = StyledText::plain(&format!("{} / {}", number(value), number(max)));
        let width = text::width(font, &text);
        Self::Number { text, width }
    }

    pub(super) fn width(&self) -> f32 {
        match self {
            Self::Row { containers, .. } => containers.nearest_as::<f32>() * STEP + 1.0,
            Self::Number { width, .. } => ICON + 2.0 + width,
        }
    }

    pub(super) fn draw(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        sprites: &Sprites,
        (x, y): (f32, f32),
    ) {
        match self {
            Self::Row { halves, containers } => {
                for index in 0..*containers {
                    let heart_x = x + index.nearest_as::<f32>() * STEP;
                    sprites
                        .container(false, false)
                        .draw(draw_list, heart_x, y, ICON, ICON);
                    let filled = index * 2;
                    if filled < *halves {
                        let half = filled + 1 == *halves;
                        sprites
                            .heart(HeartKind::Normal, false, half, false)
                            .draw(draw_list, heart_x, y, ICON, ICON);
                    }
                }
            }
            Self::Number { text, .. } => {
                sprites
                    .container(false, false)
                    .draw(draw_list, x, y, ICON, ICON);
                sprites
                    .heart(HeartKind::Normal, false, false, false)
                    .draw(draw_list, x, y, ICON, ICON);
                text::draw(
                    draw_list,
                    &painter.paint(colors::WHITE),
                    text,
                    x + ICON + 2.0,
                    y + 1.0,
                );
            }
        }
    }
}

/// `14`, `14.5`: health without needless decimals.
fn number(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_numbers_drop_zero_decimals() {
        assert_eq!(number(14.0), "14");
        assert_eq!(number(14.54), "14.5");
    }
}
