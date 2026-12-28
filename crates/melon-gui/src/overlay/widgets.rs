//! The plain widgets overlays draw: vanilla's button and text field.

use crate::hud::item_slot::ItemPainter;
use crate::sprite::GuiSprite;
use crate::text::{self, StyledText};
use crate::widgets::Rect;
use crate::widgets::button::ButtonTextures;
use melon_assets::assets::Assets;
use melon_base::gfx::quad::DrawList;
use melon_render::Resources;

/// A disabled button's label.
const DISABLED_COLOR: [f32; 3] = [160.0 / 255.0; 3];

/// How a button is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonState {
    Normal,
    /// Under the mouse.
    Hovered,
    Disabled,
}

pub struct WidgetTextures {
    button: ButtonTextures,
    /// `widget/text_field` and `widget/text_field_highlighted`.
    field: GuiSprite,
    field_focused: GuiSprite,
}

impl WidgetTextures {
    /// The widgets' sprites, uploaded.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut sprite = |name: &str| {
            let file = format!("minecraft:gui/sprites/widget/{name}.png");
            GuiSprite::load(renderer, assets, &file)
        };
        Ok(Self {
            button: ButtonTextures {
                normal: sprite("button")?,
                highlighted: sprite("button_highlighted")?,
                disabled: sprite("button_disabled")?,
            },
            field: sprite("text_field")?,
            field_focused: sprite("text_field_highlighted")?,
        })
    }

    /// A button over `rect` with its label centred.
    pub(crate) fn draw_button(
        &self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        rect: Rect,
        label: &str,
        state: ButtonState,
    ) {
        let (sprite, color) = match state {
            ButtonState::Normal => (self.button.normal, text::colors::WHITE),
            ButtonState::Hovered => (self.button.highlighted, text::colors::WHITE),
            ButtonState::Disabled => (self.button.disabled, DISABLED_COLOR),
        };
        sprite.draw(draw_list, rect.x, rect.y, rect.w, rect.h);
        let label = StyledText::plain(label);
        let x = rect.x + ((rect.w - text::width(painter.font, &label)) / 2.0).round();
        let y = rect.y + ((rect.h - 8.0) / 2.0).round();
        text::draw(draw_list, &painter.paint(color), &label, x, y);
    }

    /// A text field's box over `rect`.
    pub(crate) fn draw_field(&self, draw_list: &mut DrawList, rect: Rect, focused: bool) {
        let sprite = if focused {
            self.field_focused
        } else {
            self.field
        };
        sprite.draw(draw_list, rect.x, rect.y, rect.w, rect.h);
    }
}
