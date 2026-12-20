//! `JumpableVehicleBar`.

use super::{HEIGHT, Place, WIDTH};
use crate::sprite::GuiSprite;
use melon_base::gfx::quad::DrawList;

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
            background: load("jump_bar_background")?,
            progress: load("jump_bar_progress")?,
        })
    }
}

/// `JumpableVehicleBar.extractBackground`, filled to `charge` (0 to 1).
pub(super) fn draw(draw_list: &mut DrawList, sprites: &Sprites, charge: f32, place: Place) {
    let Place { left, top, .. } = place;
    sprites.background.draw(draw_list, left, top, WIDTH, HEIGHT);
    let progress = (charge * 181.0).floor() + if charge > 0.0 { 1.0 } else { 0.0 };
    if progress > 0.0 {
        sprites.progress.draw_region(
            draw_list,
            [WIDTH, HEIGHT],
            [0.0, 0.0],
            [left, top, progress.min(WIDTH), HEIGHT],
        );
    }
}
