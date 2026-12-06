//! The look panel (`pumpkin-mod/docs/look-panel.md`): the lines of what the
//! player looks at, in a tooltip box. Built once per change, drawn each frame.

mod hearts;
mod items;
mod part;
mod progress;

use crate::hud::bars::hearts::Sprites as HeartSprites;
use crate::hud::item_slot::ItemPainter;
use crate::text::colors;
use crate::text::font::Font;
use crate::widgets::bundle::BundleSprites;
use crate::widgets::tooltip;
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_world::item_model::StackKey;
use melon_world::look::element::Line;
use melon_world::look::panel::{Anchor, Panel};
use miraculix::cast::Cast;
use part::Part;

/// Space between the parts of a row.
const PART_GAP: f32 = 2.0;
/// Space between rows.
const ROW_GAP: f32 = 1.0;
/// Space from the content to the box's outer edge.
const PADDING: f32 = 4.0;

/// The sprites the panel draws with.
#[derive(Clone, Copy)]
pub struct LookSprites<'a> {
    pub hearts: &'a HeartSprites,
    pub bundle: &'a BundleSprites,
}

/// One line, laid out.
struct Row {
    parts: Vec<Part>,
    width: f32,
    height: f32,
}

/// The panel's lines, ready to draw.
#[derive(Default)]
pub struct LookView {
    rows: Vec<Row>,
    width: f32,
    height: f32,
}

impl LookView {
    /// Lays out `lines`, with texts in the player's language.
    #[must_use]
    pub fn new(lines: &[Line], lang: &Lang, font: &Font) -> Self {
        let rows: Vec<Row> = lines
            .iter()
            .map(|line| {
                let parts: Vec<Part> = line
                    .iter()
                    .filter_map(|element| Part::new(element, lang, font))
                    .collect();
                let gaps = parts.len().saturating_sub(1);
                let width = parts.iter().map(Part::width).sum::<f32>()
                    + PART_GAP * gaps.nearest_as::<f32>();
                let height = parts.iter().map(Part::height).fold(0.0, f32::max);
                Row {
                    parts,
                    width,
                    height,
                }
            })
            .filter(|row| !row.parts.is_empty())
            .collect();
        let width = rows.iter().map(|row| row.width).fold(0.0, f32::max);
        let gaps = rows.len().saturating_sub(1);
        let height =
            rows.iter().map(|row| row.height).sum::<f32>() + ROW_GAP * gaps.nearest_as::<f32>();
        Self {
            rows,
            width,
            height,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Visits the items shown, for baking their icons; `false` from `visit` stops.
    pub fn visit_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) -> bool {
        self.rows
            .iter()
            .flat_map(|row| &row.parts)
            .all(|part| part.visit_stacks(visit))
    }

    /// Draws the panel placed by `panel`, below `top` when at the top centre
    /// (under the boss bars).
    pub fn draw(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        sprites: LookSprites,
        panel: &Panel,
        (screen, top): ((f32, f32), f32),
    ) {
        if self.is_empty() {
            return;
        }
        let start = draw_list.vertices_len();
        let paint = painter.paint(colors::WHITE);
        tooltip::draw_box(
            draw_list,
            painter.tooltip.as_ref(),
            paint.white,
            [PADDING, PADDING, self.width, self.height],
        );
        let mut y = PADDING;
        for row in &self.rows {
            let mut x = PADDING;
            for part in &row.parts {
                let part_y = y + ((row.height - part.height()) / 2.0).floor();
                part.draw(draw_list, painter, sprites, (x, part_y));
                x += part.width() + PART_GAP;
            }
            y += row.height + ROW_GAP;
        }
        let at = place(
            panel,
            (self.width + 2.0 * PADDING, self.height + 2.0 * PADDING),
            screen,
            top,
        );
        draw_list.scale_since(start, panel.scale);
        draw_list.offset_since(start, at);
    }
}

/// The top-left corner of a `size` panel on `screen`.
fn place(panel: &Panel, size: (f32, f32), screen: (f32, f32), top: f32) -> [f32; 2] {
    let (w, h) = (size.0 * panel.scale, size.1 * panel.scale);
    let x = match panel.anchor {
        Anchor::TopLeft => panel.x,
        Anchor::Top => ((screen.0 - w) / 2.0).floor() + panel.x,
        Anchor::TopRight => screen.0 - w - panel.x,
    };
    let y = match panel.anchor {
        Anchor::Top => top + panel.y,
        Anchor::TopLeft | Anchor::TopRight => panel.y,
    };
    [
        x.clamp(0.0, (screen.0 - w).max(0.0)),
        y.clamp(0.0, (screen.1 - h).max(0.0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_place_the_panel() {
        let panel = |anchor| Panel {
            anchor,
            x: 2.0,
            y: 4.0,
            scale: 2.0,
            ..Panel::default()
        };
        assert_eq!(
            place(&panel(Anchor::TopLeft), (50.0, 20.0), (400.0, 300.0), 30.0),
            [2.0, 4.0]
        );
        assert_eq!(
            place(&panel(Anchor::Top), (50.0, 20.0), (400.0, 300.0), 30.0),
            [152.0, 34.0]
        );
        assert_eq!(
            place(&panel(Anchor::TopRight), (50.0, 20.0), (400.0, 300.0), 30.0),
            [298.0, 4.0]
        );
    }
}
