//! The bar over the hotbar (vanilla `gui/contextualbar`): the experience, the mount's jump
//! or the locator bar, whichever matters now.

pub mod experience;
pub mod jump;
pub mod locator;

use super::{PlayerStatus, StatusFlag};
use crate::hud::item_slot::ItemPainter;
use crate::sprite::GuiSprite;
use melon_assets::assets::Assets;
use melon_base::gfx::quad::DrawList;
use melon_render::Resources;

/// `ContextualBar.WIDTH` and `HEIGHT`.
const WIDTH: f32 = 182.0;
const HEIGHT: f32 = 5.0;
/// `ContextualBar.MARGIN_BOTTOM`.
const MARGIN_BOTTOM: f32 = 24.0;

/// All the bars' sprites.
pub struct Sprites {
    experience: experience::Sprites,
    jump: jump::Sprites,
    locator: locator::Sprites,
}

impl Sprites {
    /// Every bar's sprites, uploaded.
    ///
    /// # Errors
    ///
    /// When one can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let locator = locator::Sprites::load(renderer, assets)?;
        let mut load = |name: &str| hud_sprite(renderer, assets, name);
        Ok(Self {
            experience: experience::Sprites::load(&mut load)?,
            jump: jump::Sprites::load(&mut load)?,
            locator,
        })
    }
}

/// `minecraft:hud/<name>`.
fn hud_sprite(
    renderer: &mut dyn Resources,
    assets: &Assets,
    name: &str,
) -> anyhow::Result<GuiSprite> {
    let id = format!("minecraft:gui/sprites/hud/{name}.png");
    GuiSprite::load(renderer, assets, &id)
}

/// `Hud.ContextualInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bar {
    Experience,
    Locator,
    Jump,
}

/// `Hud.nextContextualInfoState`: with waypoints the locator bar shows, unless the jump is
/// being charged or the experience just changed.
fn choose(status: &PlayerStatus, waypoints: bool) -> Option<Bar> {
    // `MultiPlayerGameMode.hasExperience`.
    let experience = status.can_hurt();
    if waypoints {
        Some(if status.jump_bar.is_some_and(|charge| charge > 0.0) {
            Bar::Jump
        } else if experience && status.experience_display.has_priority() {
            Bar::Experience
        } else {
            Bar::Locator
        })
    } else if status.jump_bar.is_some() {
        Some(Bar::Jump)
    } else {
        experience.then_some(Bar::Experience)
    }
}

/// Where a bar goes.
#[derive(Clone, Copy, Debug)]
struct Place {
    left: f32,
    top: f32,
    /// The GUI's width.
    width: f32,
}

/// The bar of `Hud.extractHotbarAndDecorations`, with the level over it. `dots` are the
/// waypoints in view, `None` when the server tracks none.
pub fn draw(
    draw_list: &mut DrawList,
    sprites: &Sprites,
    painter: ItemPainter,
    status: &PlayerStatus,
    dots: Option<&[locator::Dot<'_>]>,
    (width, height): (f32, f32),
) {
    let place = Place {
        left: ((width - WIDTH) / 2.0).floor(),
        top: height - MARGIN_BOTTOM - HEIGHT,
        width,
    };
    let bar = choose(status, dots.is_some());
    match bar {
        Some(Bar::Experience) => {
            experience::draw(draw_list, &sprites.experience, status, place);
        }
        Some(Bar::Jump) => jump::draw(
            draw_list,
            &sprites.jump,
            (
                status.jump_bar.unwrap_or(0.0),
                status.flags.on(StatusFlag::JumpCooldown),
            ),
            place,
        ),
        Some(Bar::Locator) => locator::draw_background(draw_list, &sprites.locator, place),
        None => {}
    }
    if status.can_hurt() && status.experience_level > 0 {
        experience::draw_level(draw_list, painter, status.experience_level, (width, height));
    }
    if bar == Some(Bar::Locator) {
        locator::draw_dots(draw_list, &sprites.locator, dots.unwrap_or_default(), place);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_world::game_mode::GameMode;

    #[test]
    fn the_locator_bar_gives_way_to_what_matters_more() {
        let mut status = PlayerStatus::default();
        assert_eq!(choose(&status, false), Some(Bar::Experience));
        assert_eq!(choose(&status, true), Some(Bar::Locator));
        // A new player's first experience is what the server sends on joining.
        status.experience_display.changed();
        assert_eq!(choose(&status, true), Some(Bar::Locator));
        status.experience_display.changed();
        assert_eq!(choose(&status, true), Some(Bar::Experience));
        status.jump_bar = Some(0.5);
        assert_eq!(choose(&status, true), Some(Bar::Jump));
        status.jump_bar = Some(0.0);
        for _ in 0..100 {
            status.experience_display.tick();
        }
        assert_eq!(choose(&status, true), Some(Bar::Locator));
        assert_eq!(choose(&status, false), Some(Bar::Jump));
        status.jump_bar = None;
        status.game_mode = GameMode::Creative;
        assert_eq!(choose(&status, true), Some(Bar::Locator));
        assert_eq!(choose(&status, false), None);
    }
}
