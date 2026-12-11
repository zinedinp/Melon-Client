//! The look panel (`pumpkin-mod/docs/look-panel.md`): the lines of what the
//! player looks at, in a tooltip box. Built once per change, drawn each frame.

mod hearts;
mod icons;
mod items;
mod part;
mod progress;

pub use icons::LookIcons;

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
use melon_world::look::panel::{Anchor, Panel, Side};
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
    /// What `icon` elements name.
    pub icons: &'a LookIcons,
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

    /// The sprite ids its `icon` elements show, for [`LookIcons::prepare`].
    pub fn icon_ids(&self) -> impl Iterator<Item = &str> {
        self.rows
            .iter()
            .flat_map(|row| &row.parts)
            .filter_map(Part::icon)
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
        self.draw_box(draw_list, painter, panel.background_alpha);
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

    /// The tooltip box, its background `alpha` (0 to 255) opaque.
    fn draw_box(&self, draw_list: &mut DrawList, painter: ItemPainter, alpha: u8) {
        let start = draw_list.vertices_len();
        let content = [PADDING, PADDING, self.width, self.height];
        let Some(sprites) = painter.tooltip.as_ref() else {
            tooltip::draw_box(draw_list, None, painter.paint(colors::WHITE).white, content);
            fade(draw_list, start, alpha);
            return;
        };
        // As `tooltip::draw_box`: the sprites reach 12 pixels past the content.
        let [x, y, w, h] = content;
        let (left, top, width, height) = (x - 12.0, y - 12.0, w + 24.0, h + 24.0);
        sprites.background.draw(draw_list, left, top, width, height);
        fade(draw_list, start, alpha);
        sprites.frame.draw(draw_list, left, top, width, height);
    }
}

/// Multiplies the opacity of the vertices since `start` by `alpha` / 255.
fn fade(draw_list: &mut DrawList, start: usize, alpha: u8) {
    if alpha == u8::MAX {
        return;
    }
    for vertex in &mut draw_list.vertices[start..] {
        let faded = u16::from(vertex.color[3]) * u16::from(alpha) / u16::from(u8::MAX);
        vertex.color[3] = faded.saturating_as::<u8>();
    }
}

/// The top-left corner of a `size` panel on `screen`: offset inwards from
/// an edge, right and down from a middle.
fn place(panel: &Panel, size: (f32, f32), screen: (f32, f32), top: f32) -> [f32; 2] {
    let (w, h) = (size.0 * panel.scale, size.1 * panel.scale);
    let (across, down) = panel.anchor.sides();
    let x = match across {
        Side::Start => panel.x,
        Side::Middle => ((screen.0 - w) / 2.0).floor() + panel.x,
        Side::End => screen.0 - w - panel.x,
    };
    let y = match down {
        // Top centre: under the boss bars.
        Side::Start if panel.anchor == Anchor::Top => top + panel.y,
        Side::Start => panel.y,
        Side::Middle => ((screen.1 - h) / 2.0).floor() + panel.y,
        Side::End => screen.1 - h - panel.y,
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
        for (anchor, at) in [
            (Anchor::Left, [2.0, 134.0]),
            (Anchor::Center, [152.0, 134.0]),
            (Anchor::Right, [298.0, 134.0]),
            (Anchor::BottomLeft, [2.0, 256.0]),
            (Anchor::Bottom, [152.0, 256.0]),
            (Anchor::BottomRight, [298.0, 256.0]),
        ] {
            assert_eq!(
                place(&panel(anchor), (50.0, 20.0), (400.0, 300.0), 30.0),
                at,
                "{anchor:?}"
            );
        }
        // Kept on the screen.
        let far = Panel {
            anchor: Anchor::BottomRight,
            x: -500.0,
            y: 900.0,
            ..Panel::default()
        };
        assert_eq!(place(&far, (50.0, 20.0), (400.0, 300.0), 0.0), [350.0, 0.0]);
    }

    #[test]
    fn fading_scales_only_the_box() {
        let mut list = DrawList::new();
        let white = melon_base::gfx::TextureId(0);
        list.push_fill(white, 0.0, 0.0, 1.0, 1.0, [1.0, 1.0, 1.0, 1.0]);
        let start = list.vertices_len();
        list.push_fill(white, 0.0, 0.0, 1.0, 1.0, [1.0, 1.0, 1.0, 1.0]);
        fade(&mut list, start, 128);
        assert_eq!(list.vertices[0].color[3], 255);
        assert!(list.vertices[start..].iter().all(|v| v.color[3] == 128));
    }
}
