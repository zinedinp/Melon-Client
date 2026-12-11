//! One element of a line, ready to draw.

use super::{LookSprites, hearts, icons, items, progress};
use crate::hud::item_slot::ItemPainter;
use crate::text::font::Font;
use crate::text::{self, StyledText, colors};
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_world::item_model::StackKey;
use melon_world::look::element::Element;
use miraculix::cast::Cast;

/// Text height in a row.
const TEXT_HEIGHT: f32 = 9.0;

/// A laid-out element.
pub(super) enum Part {
    Text {
        text: StyledText,
        width: f32,
    },
    Items(items::Grid),
    Progress(progress::Bar),
    Hearts(hearts::Hearts),
    Space(f32),
    /// A GUI sprite, by id.
    Icon(String),
}

impl Part {
    /// `None` for an element with nothing to show (an unknown item, say).
    pub(super) fn new(element: &Element, lang: &Lang, font: &Font) -> Option<Self> {
        Some(match element {
            Element::Text(component) => {
                let text = StyledText::from_component(component, lang);
                let width = text::width(font, &text);
                Self::Text { text, width }
            }
            Element::Item(item) => Self::Items(items::Grid::new(std::slice::from_ref(item), 1)?),
            Element::Items { items, columns } => Self::Items(items::Grid::new(items, *columns)?),
            Element::Progress {
                fraction,
                text,
                color,
            } => Self::Progress(progress::Bar::new(
                *fraction,
                text.as_ref(),
                *color,
                lang,
                font,
            )),
            Element::Hearts { value, max } => Self::Hearts(hearts::Hearts::new(*value, *max, font)),
            Element::Space(width) => Self::Space(width.nearest_as()),
            Element::Icon(id) => Self::Icon(id.clone()),
        })
    }

    pub(super) fn width(&self) -> f32 {
        match self {
            Self::Text { width, .. } | Self::Space(width) => *width,
            Self::Items(grid) => grid.width(),
            Self::Progress(bar) => bar.width(),
            Self::Hearts(hearts) => hearts.width(),
            Self::Icon(_) => icons::SIZE,
        }
    }

    pub(super) fn height(&self) -> f32 {
        match self {
            Self::Text { .. } => TEXT_HEIGHT,
            Self::Items(grid) => grid.height(),
            Self::Progress(_) => progress::HEIGHT,
            Self::Hearts(_) => hearts::HEIGHT,
            Self::Space(_) => 0.0,
            Self::Icon(_) => icons::SIZE,
        }
    }

    pub(super) fn visit_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) -> bool {
        match self {
            Self::Items(grid) => grid.visit_stacks(visit),
            _ => true,
        }
    }

    /// The sprite id it shows, if any.
    pub(super) fn icon(&self) -> Option<&str> {
        match self {
            Self::Icon(id) => Some(id),
            _ => None,
        }
    }

    pub(super) fn draw(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        sprites: LookSprites,
        at: (f32, f32),
    ) {
        match self {
            Self::Text { text, .. } => {
                text::draw(draw_list, &painter.paint(colors::WHITE), text, at.0, at.1);
            }
            Self::Items(grid) => grid.draw(draw_list, painter, at),
            Self::Progress(bar) => bar.draw(draw_list, painter, sprites.bundle, at),
            Self::Hearts(row) => row.draw(draw_list, painter, sprites.hearts, at),
            Self::Space(_) => {}
            Self::Icon(id) => {
                if let Some(sprite) = sprites.icons.get(id) {
                    sprite.draw(draw_list, at.0, at.1, icons::SIZE, icons::SIZE);
                }
            }
        }
    }
}
