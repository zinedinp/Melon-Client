//! The `toast/*` sprites.

use super::TutorialIcon;
use crate::sprite::GuiSprite;
use melon_assets::assets::Assets;
use melon_render::Resources;

/// The `toast/*` sprites.
pub struct ToastSprites {
    pub system: GuiSprite,
    pub recipe: GuiSprite,
    pub tutorial: GuiSprite,
    pub advancement: GuiSprite,
    /// [`TutorialIcon`]'s, in its order.
    pub icons: [GuiSprite; TutorialIcon::ALL.len()],
}

impl ToastSprites {
    /// The sprites, uploaded.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let path = |name: &str| format!("minecraft:gui/sprites/{name}.png");
        let mut icons = Vec::with_capacity(TutorialIcon::ALL.len());
        for icon in TutorialIcon::ALL {
            let names = [Some(icon.sprite()), icon.old_sprite()];
            let paths: Vec<String> = names.into_iter().flatten().map(path).collect();
            let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
            icons.push(GuiSprite::load_first(renderer, assets, &paths)?);
        }
        let mut load = |name: &str| GuiSprite::load(renderer, assets, &path(name));
        Ok(Self {
            system: load("toast/system")?,
            recipe: load("toast/recipe")?,
            tutorial: load("toast/tutorial")?,
            advancement: load("toast/advancement")?,
            icons: icons
                .try_into()
                .map_err(|_| anyhow::anyhow!("tutorial icons missing"))?,
        })
    }
}
