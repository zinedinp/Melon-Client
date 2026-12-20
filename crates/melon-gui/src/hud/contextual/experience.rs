//! `ExperienceBar`, and the level over every bar.

use super::{HEIGHT, MARGIN_BOTTOM, Place, WIDTH};
use crate::hud::PlayerStatus;
use crate::hud::item_slot::ItemPainter;
use crate::sprite::GuiSprite;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;

/// `Hud.willPrioritizeExperienceInfo`: ticks a change shows instead of the locator bar.
const DISPLAY_TICKS: u32 = 100;

/// `LocalPlayer.experienceDisplayStartTick`: when the experience last came to the fore.
#[derive(Clone, Copy, Debug, Default)]
pub struct Display {
    /// The new player's first change, the server's own on joining, has come.
    started: bool,
    left: u32,
}

impl Display {
    /// `setExperienceDisplayStartTickToTickCount`: the progress changed.
    pub fn changed(&mut self) {
        if self.started {
            self.left = DISPLAY_TICKS;
        }
        self.started = true;
    }

    /// An open screen that spends levels keeps it up.
    pub fn hold(&mut self) {
        self.started = true;
        self.left = DISPLAY_TICKS;
    }

    /// Once a tick.
    pub fn tick(&mut self) {
        self.left = self.left.saturating_sub(1);
    }

    pub(super) fn has_priority(self) -> bool {
        self.left > 0
    }
}

pub struct Sprites {
    background: GuiSprite,
    progress: GuiSprite,
}

impl Sprites {
    /// The bar's sprites, by `load`.
    ///
    /// # Errors
    ///
    /// When `load` fails for one of them.
    pub fn load(load: &mut impl FnMut(&str) -> anyhow::Result<GuiSprite>) -> anyhow::Result<Self> {
        Ok(Self {
            background: load("experience_bar_background")?,
            progress: load("experience_bar_progress")?,
        })
    }
}

/// `ExperienceBar.extractBackground`.
pub(super) fn draw(
    draw_list: &mut DrawList,
    sprites: &Sprites,
    status: &PlayerStatus,
    place: Place,
) {
    let Place { left, top, .. } = place;
    sprites.background.draw(draw_list, left, top, WIDTH, HEIGHT);
    let progress = (status.experience_progress.clamp(0.0, 1.0) * 183.0)
        .floor()
        .min(WIDTH);
    if progress > 0.0 {
        sprites.progress.draw_region(
            draw_list,
            [WIDTH, HEIGHT],
            [0.0, 0.0],
            [left, top, progress, HEIGHT],
        );
    }
}

/// `ContextualBar.extractExperienceLevel`.
pub(super) fn draw_level(
    draw_list: &mut DrawList,
    painter: ItemPainter,
    level: i32,
    (width, height): (f32, f32),
) {
    let (font, pages) = (painter.font, painter.font_textures);
    let text = level.to_string();
    let x = ((width - font.text_width(&text)) / 2.0).floor();
    let y = height - MARGIN_BOTTOM - 9.0 - 2.0;
    let black = argb(0xFF00_0000);
    for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
        font.push_text_flat(draw_list, pages, &text, x + dx, y + dy, black);
    }
    font.push_text_flat(draw_list, pages, &text, x, y, argb(0xFF80_FF20));
}
