//! The chat's sprites: the modified icon and Melon's signing lock.

use crate::sprite::GuiSprite;
use melon_assets::assets::Assets;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_render::Resources;

/// The lock's size in pixels; open, its shackle sticks out above.
pub const LOCK_SIZE: [f32; 2] = [10.0, 14.0];
/// How far the open shackle is lifted.
const OPEN_LIFT: f32 = 3.0;
/// The shackle's rows, above the body.
const SHACKLE_ROWS: f32 = 6.0;
/// `ChatFormatting.RED` for a lock that blocks sending.
const REQUIRED_TINT: [f32; 4] = [1.0, 85.0 / 255.0, 85.0 / 255.0, 1.0];

/// Whether this client's chat is signed, shown by the lock in the chat input.
///
/// Melon only: vanilla shows no such state while typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lock {
    /// Messages are signed: a closed lock.
    Signed,
    /// Messages go out unsigned: an open lock.
    Unsigned,
    /// The server only takes signed messages and this client can't sign: a red open lock.
    Required,
}

impl Lock {
    /// The tooltip's translation key.
    #[must_use]
    pub fn tooltip_key(self) -> &'static str {
        match self {
            Self::Signed => "melon.chat.lock.signed",
            Self::Unsigned => "melon.chat.lock.unsigned",
            Self::Required => "melon.chat.lock.required",
        }
    }
}

pub struct ChatTextures {
    /// `icon/chat_modified`.
    pub(crate) modified: GuiSprite,
    /// `container/cartography_table/locked`, the closed lock.
    lock: TextureId,
    /// `widget/button` and `widget/button_highlighted`, for the in-bed chat.
    pub(crate) button: GuiSprite,
    pub(crate) button_highlighted: GuiSprite,
}

impl ChatTextures {
    /// The chat's sprites, uploaded.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        Ok(Self {
            modified: GuiSprite::load(
                renderer,
                assets,
                "minecraft:gui/sprites/icon/chat_modified.png",
            )?,
            lock: renderer.asset_texture(
                assets,
                "minecraft:gui/sprites/container/cartography_table/locked.png",
            )?,
            button: GuiSprite::load(renderer, assets, "minecraft:gui/sprites/widget/button.png")?,
            button_highlighted: GuiSprite::load(
                renderer,
                assets,
                "minecraft:gui/sprites/widget/button_highlighted.png",
            )?,
        })
    }

    /// The lock with its body's top left at `(x, y)`. The open lock is the closed
    /// one with its shackle lifted and only its right leg still in the body.
    pub(crate) fn draw_lock(&self, list: &mut DrawList, lock: Lock, x: f32, y: f32) {
        let [width, height] = LOCK_SIZE;
        let (tint, open) = match lock {
            Lock::Signed => ([1.0; 4], false),
            Lock::Unsigned => ([1.0; 4], true),
            Lock::Required => (REQUIRED_TINT, true),
        };
        if !open {
            list.push_rect(self.lock, [x, y, width, height], [0.0, 0.0, 1.0, 1.0], tint);
            return;
        }
        let split = SHACKLE_ROWS / height;
        list.push_rect(
            self.lock,
            [x, y + SHACKLE_ROWS, width, height - SHACKLE_ROWS],
            [0.0, split, 1.0, 1.0],
            tint,
        );
        list.push_rect(
            self.lock,
            [x, y - OPEN_LIFT, width, SHACKLE_ROWS],
            [0.0, 0.0, 1.0, split],
            tint,
        );
        // The right leg, columns 6 to 8 of the shackle's last row, down into the body.
        let row = [(SHACKLE_ROWS - 1.0) / height, split];
        list.push_rect(
            self.lock,
            [x + 6.0, y + SHACKLE_ROWS - OPEN_LIFT, 3.0, OPEN_LIFT],
            [0.6, row[0], 0.9, row[1]],
            tint,
        );
    }
}
