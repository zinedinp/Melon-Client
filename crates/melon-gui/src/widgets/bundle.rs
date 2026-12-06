//! `ClientBundleTooltip`'s parts: the fullness bar and the item slot. The
//! bundle tooltip itself is not drawn yet; the look panel uses the bar.

use crate::hud::item_slot::ItemPainter;
use crate::sprite::GuiSprite;
use crate::text::{self, StyledText, TextPaint};
use melon_assets::assets::Assets;
use melon_base::gfx::quad::DrawList;
use melon_render::Resources;
use melon_world::item_model::StackKey;

/// `PROGRESSBAR_WIDTH`, `PROGRESSBAR_HEIGHT`.
pub const BAR_WIDTH: f32 = 96.0;
pub const BAR_HEIGHT: f32 = 13.0;
/// `SLOT_SIZE`, `SLOT_MARGIN`.
pub const SLOT_SIZE: f32 = 24.0;
const SLOT_MARGIN: f32 = 4.0;

/// The `container/bundle/*` sprites.
#[derive(Clone, Copy)]
pub struct BundleSprites {
    bar_border: GuiSprite,
    bar_fill: GuiSprite,
    bar_full: GuiSprite,
    slot_background: GuiSprite,
    slot_highlight_back: GuiSprite,
    slot_highlight_front: GuiSprite,
}

impl BundleSprites {
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut load = |name: &str| {
            GuiSprite::load(
                renderer,
                assets,
                &format!("minecraft:gui/sprites/container/bundle/{name}.png"),
            )
        };
        Ok(Self {
            bar_border: load("bundle_progressbar_border")?,
            bar_fill: load("bundle_progressbar_fill")?,
            bar_full: load("bundle_progressbar_full")?,
            slot_background: load("slot_background")?,
            slot_highlight_back: load("slot_highlight_back")?,
            slot_highlight_front: load("slot_highlight_front")?,
        })
    }
}

/// How the bar fills.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// `bundle_progressbar_fill`, `bundle_progressbar_full` from 1 on.
    Bundle,
    /// A solid ARGB colour instead of the sprites.
    Color([f32; 4]),
}

/// `ClientBundleTooltip.extractProgressbar` at `width` (vanilla: [`BAR_WIDTH`]),
/// `fraction` filled, `text` centred on it.
pub fn progress_bar(
    draw_list: &mut DrawList,
    sprites: &BundleSprites,
    paint: &TextPaint,
    [x, y, width]: [f32; 3],
    fraction: f32,
    fill: Fill,
    text: Option<(&StyledText, f32)>,
) {
    // `getProgressBarFill`: truncated, 2 short of the border.
    let filled = ((width - 2.0) * fraction).trunc().clamp(0.0, width - 2.0);
    match fill {
        Fill::Bundle => {
            let sprite = if fraction >= 1.0 {
                sprites.bar_full
            } else {
                sprites.bar_fill
            };
            if filled > 0.0 {
                sprite.draw(draw_list, x + 1.0, y, filled, BAR_HEIGHT);
            }
        }
        Fill::Color(color) => draw_list.push_fill(
            paint.white,
            x + 1.0,
            y + 1.0,
            filled,
            BAR_HEIGHT - 2.0,
            color,
        ),
    }
    sprites.bar_border.draw(draw_list, x, y, width, BAR_HEIGHT);
    if let Some((text, text_width)) = text {
        // `centeredText`: `x - width / 2`, in whole pixels.
        let left = (x + (width / 2.0).floor() - (text_width / 2.0).floor()).floor();
        text::draw(draw_list, paint, text, left, y + 3.0);
    }
}

/// `ClientBundleTooltip.extractSlot`: the slot sprite, the item 4 pixels in, and
/// the highlight over it when `selected`.
pub fn slot(
    draw_list: &mut DrawList,
    sprites: &BundleSprites,
    painter: ItemPainter,
    stack: &(impl StackKey + ?Sized),
    (x, y): (f32, f32),
    selected: bool,
) {
    let back = if selected {
        sprites.slot_highlight_back
    } else {
        sprites.slot_background
    };
    back.draw(draw_list, x, y, SLOT_SIZE, SLOT_SIZE);
    painter.stack(draw_list, stack, x + SLOT_MARGIN, y + SLOT_MARGIN);
    if selected {
        sprites
            .slot_highlight_front
            .draw(draw_list, x, y, SLOT_SIZE, SLOT_SIZE);
    }
}
