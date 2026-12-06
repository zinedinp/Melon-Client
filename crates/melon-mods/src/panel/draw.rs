//! Drawing held panels each frame: the ops in order, animations from the
//! host's ticks, and the tooltip of what is under the mouse.

use melon_assets::i18n::Lang;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;
use melon_gui::hud::item_slot::{self, ItemPainter};
use melon_gui::text::{self, StyledText, TextPaint};
use miraculix::cast::Cast;

use super::fields::FieldInputs;
use super::prepared::{Bounds, ItemTooltip, Op, Prepared, contains, cycled};
use super::textures::PanelTextures;
use crate::bindings::types::{Align, Direction};

/// What drawing panels needs from the frame.
pub struct PanelDraw<'a, 'b> {
    pub list: &'b mut DrawList,
    pub painter: ItemPainter<'a>,
    pub textures: &'a PanelTextures,
    pub lang: &'a Lang,
    /// The GUI's size in GUI pixels.
    pub size: (f32, f32),
    /// The entity drawn for an `entity` op: its type, box and picture.
    pub entity: Option<(&'a str, [f32; 4], TextureId)>,
}

/// The host's clocks for animations, in ticks.
#[derive(Clone, Copy)]
pub(crate) struct Clocks {
    /// Progress bars.
    pub ticks: u32,
    /// Cycling slots; stands still while Shift is held.
    pub cycle: u32,
    /// The partial tick, for smooth progress.
    pub partial: f32,
}

/// An entity a panel shows, for the game's entity preview.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityRequest {
    /// `minecraft:zombie`.
    pub entity: String,
    /// `[x, y, w, h]` in GUI pixels.
    pub rect: [f32; 4],
}

/// What a frame of panels leaves for the caller.
#[derive(Default)]
pub(crate) struct Drawn {
    /// The tooltip under the mouse, to draw over everything.
    pub tooltip: Option<Vec<StyledText>>,
    pub entities: Vec<EntityRequest>,
}

/// Vanilla's `Font.adjustColor`: text with almost no alpha is opaque.
const fn text_color(color: u32) -> [f32; 4] {
    if color & 0xFC00_0000 == 0 {
        argb(color | 0xFF00_0000)
    } else {
        argb(color)
    }
}

fn item_lines(lang: &Lang, stack: &pumpkin_data::item_stack::ItemStack, tooltip: &ItemTooltip) -> Option<Vec<StyledText>> {
    if !tooltip.shown || stack.is_empty() {
        return None;
    }
    let mut lines = item_slot::tooltip_lines(lang, stack);
    lines.extend(tooltip.extra.iter().cloned());
    Some(lines)
}

/// `text` cut to `max` pixels with `...`.
fn ellipsized(painter: &ItemPainter, text: &StyledText, max: f32) -> StyledText {
    if text::width(painter.font, text) <= max {
        return text.clone();
    }
    let plain = text.to_plain();
    let dots = painter.font.text_width("...");
    let mut out = String::new();
    let mut width = 0.0;
    for c in plain.chars() {
        let advance = painter.font.advance(c);
        if width + advance + dots > max {
            break;
        }
        width += advance;
        out.push(c);
    }
    out.push_str("...");
    let color = text.spans.first().and_then(|s| s.style.color);
    match color {
        Some(color) => StyledText::colored(&out, color),
        None => StyledText::plain(&out),
    }
}

/// Draws `panel`; the tooltip under `mouse` and its entities go to `drawn`.
pub(crate) fn draw(
    frame: &mut PanelDraw,
    panel: &Prepared,
    (mouse, clocks, fields): ((f32, f32), Clocks, &FieldInputs),
    drawn: &mut Drawn,
) {
    let painter = frame.painter;
    let white = painter.white;
    draw_ops(frame, panel, (mouse, clocks, fields), drawn);
    // The region under the mouse lights up, if it asks to.
    let hovered = panel
        .regions
        .iter()
        .rev()
        .find(|r| contains(super::prepared::bounds(&r.rect), mouse));
    if let Some(region) = hovered
        && let Some(color) = region.hover
    {
        let [x, y, w, h] = super::prepared::bounds(&region.rect);
        frame.list.push_fill(white, x, y, w, h, argb(color));
    }
}

/// The ops of `panel` in order.
fn draw_ops(
    frame: &mut PanelDraw,
    panel: &Prepared,
    (mouse, clocks, fields): ((f32, f32), Clocks, &FieldInputs),
    drawn: &mut Drawn,
) {
    let painter = frame.painter;
    let white = painter.white;
    for op in &panel.ops {
        match op {
            Op::Item {
                stack,
                at,
                decorations,
                tooltip,
            } => {
                if *decorations {
                    painter.stack(frame.list, stack, at.0, at.1);
                } else {
                    painter.icon(frame.list, stack, at.0, at.1);
                }
                if contains([at.0, at.1, 16.0, 16.0], mouse)
                    && let Some(lines) = item_lines(frame.lang, stack, tooltip)
                {
                    drawn.tooltip = Some(lines);
                }
            }
            Op::Cycle {
                stacks,
                at,
                period,
                tooltip,
            } => {
                let Some(stack) = cycled(stacks, *period, clocks.cycle) else {
                    continue;
                };
                painter.stack(frame.list, stack, at.0, at.1);
                if contains([at.0, at.1, 16.0, 16.0], mouse)
                    && let Some(lines) = item_lines(frame.lang, stack, tooltip)
                {
                    drawn.tooltip = Some(lines);
                }
            }
            Op::Sprite { id, rect } => frame.textures.sprite(frame.list, id, *rect),
            Op::Texture { id, rect, uv } => frame.textures.part(frame.list, id, *rect, *uv),
            Op::Text {
                text,
                at,
                color,
                shadow,
                align,
                max_width,
            } => {
                let text = match max_width {
                    Some(max) => ellipsized(&painter, text, *max),
                    None => text.clone(),
                };
                let width = text::width(painter.font, &text);
                let left = match align {
                    Align::Left => at.0,
                    Align::Center => at.0 - (width / 2.0).floor(),
                    Align::Right => at.0 - width,
                };
                let [red, green, blue, alpha] = text_color(*color);
                let paint = TextPaint {
                    color: [red, green, blue],
                    alpha,
                    shadow: *shadow,
                    ..TextPaint::new(painter.font, painter.font_textures, white)
                };
                text::draw(frame.list, &paint, &text, left, at.1);
            }
            Op::Fill { rect, color } => {
                let [x, y, w, h] = *rect;
                frame.list.push_fill(white, x, y, w, h, argb(*color));
            }
            Op::Progress {
                id,
                rect,
                direction,
                ticks,
            } => {
                let time = (clocks.ticks % ticks).nearest_as::<f32>() + clocks.partial;
                let part = (time / ticks.nearest_as::<f32>()).clamp(0.0, 1.0);
                progress(frame, id, *rect, *direction, part);
            }
            Op::Tooltip { rect, lines } => {
                if contains(*rect, mouse) && !lines.is_empty() {
                    drawn.tooltip = Some(lines.clone());
                }
            }
            Op::Entity { entity, rect } => draw_entity(frame, entity, *rect, drawn),
            Op::Field { field, rect } => {
                if let Some(ui) = fields.by_id.get(field) {
                    draw_field(frame, ui, *rect);
                }
            }
        }
    }
}

/// The entity's picture, if the game drew it for this op; asks for it.
fn draw_entity(frame: &mut PanelDraw, entity: &str, rect: Bounds, drawn: &mut Drawn) {
    if let Some((shown, at, picture)) = frame.entity
        && shown == entity
        && at.map(f32::to_bits) == rect.map(f32::to_bits)
    {
        frame.list.push_rect(picture, rect, [0.0, 0.0, 1.0, 1.0], [1.0; 4]);
    }
    drawn.entities.push(EntityRequest {
        entity: entity.to_owned(),
        rect,
    });
}

/// `part` of a sprite from the side `direction` starts at.
fn progress(frame: &mut PanelDraw, id: &str, [x, y, w, h]: Bounds, direction: Direction, part: f32) {
    let (rect, uv) = match direction {
        Direction::Right => {
            let pw = (w * part).ceil();
            ([x, y, pw, h], [0.0, 0.0, pw / w, 1.0])
        }
        Direction::Left => {
            let pw = (w * part).ceil();
            ([x + w - pw, y, pw, h], [1.0 - pw / w, 0.0, 1.0, 1.0])
        }
        Direction::Down => {
            let ph = (h * part).ceil();
            ([x, y, w, ph], [0.0, 0.0, 1.0, ph / h])
        }
        Direction::Up => {
            let ph = (h * part).ceil();
            ([x, y + h - ph, w, ph], [0.0, 1.0 - ph / h, 1.0, 1.0])
        }
    };
    if rect[2] > 0.0 && rect[3] > 0.0 {
        frame.textures.part(frame.list, id, rect, uv);
    }
}

/// `EditBox.renderWidget`: the frame, then the text or the hint.
fn draw_field(frame: &mut PanelDraw, ui: &super::fields::FieldUi, [x, y, w, h]: Bounds) {
    let sprite = if ui.focused {
        "minecraft:widget/text_field_highlighted"
    } else {
        "minecraft:widget/text_field"
    };
    frame.textures.sprite(frame.list, sprite, [x, y, w, h]);
    let at = (x + 4.0, y + (h - 8.0) / 2.0);
    let painter = frame.painter;
    if ui.input.is_empty() && !ui.focused {
        let mut hint = StyledText::default();
        let mut style = text::TextStyle::colored(text::rgb([0xAA; 3]));
        style.formats.set(text::Format::Italic, true);
        hint.push(&ui.hint, &style);
        text::draw(frame.list, &painter.paint([1.0; 3]), &hint, at.0, at.1);
        return;
    }
    ui.input
        .draw(frame.list, painter.glyphs(), at, w - 8.0, argb(ui.color), ui.focused);
}

/// The sprites fields draw with, beside the ones ops name.
pub(crate) const FIELD_SPRITES: [&str; 2] = [
    "minecraft:widget/text_field",
    "minecraft:widget/text_field_highlighted",
];
