//! `JumpableVehicleBar`.

use super::{HEIGHT, Place, WIDTH};
use crate::sprite::GuiSprite;
use melon_base::gfx::quad::DrawList;

pub struct Sprites {
    background: GuiSprite,
    cooldown: GuiSprite,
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
            cooldown: load("jump_bar_cooldown")?,
            progress: load("jump_bar_progress")?,
        })
    }
}

/// `JumpableVehicleBar.extractBackground`, filled to `charge` (0 to 1), or
/// greyed out while the mount's jump cools down.
pub(super) fn draw(
    draw_list: &mut DrawList,
    sprites: &Sprites,
    (charge, cooldown): (f32, bool),
    place: Place,
) {
    let Place { left, top, .. } = place;
    sprites.background.draw(draw_list, left, top, WIDTH, HEIGHT);
    if cooldown {
        sprites.cooldown.draw(draw_list, left, top, WIDTH, HEIGHT);
        return;
    }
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
