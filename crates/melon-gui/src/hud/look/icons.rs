//! `icon`: GUI sprites by id, loaded on the main thread the first time a
//! line shows them.

use crate::sprite::GuiSprite;
use melon_assets::assets::Assets;
use melon_render::Resources;
use rustc_hash::FxHashMap;

/// A sprite's size in a line.
pub(super) const SIZE: f32 = 9.0;

/// By sprite id; `None` for one that failed to load.
#[derive(Default)]
pub struct LookIcons {
    by_id: FxHashMap<String, Option<GuiSprite>>,
}

impl LookIcons {
    /// Loads the ids in `wanted` not tried yet; a missing one is warned about once.
    pub fn prepare<'a>(
        &mut self,
        renderer: &mut dyn Resources,
        assets: &Assets,
        wanted: impl IntoIterator<Item = &'a str>,
    ) {
        for id in wanted {
            if self.by_id.contains_key(id) {
                continue;
            }
            let sprite = GuiSprite::try_load(renderer, assets, &sprite_path(id))
                .inspect_err(|e| melon_base::warn!("Look panel icon: {e}"))
                .ok();
            self.by_id.insert(id.to_owned(), sprite);
        }
    }

    pub(super) fn get(&self, id: &str) -> Option<&GuiSprite> {
        self.by_id.get(id)?.as_ref()
    }
}

/// `minecraft:icon/checkmark` is `minecraft:gui/sprites/icon/checkmark.png`.
fn sprite_path(id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("{namespace}:gui/sprites/{path}.png")
}

#[cfg(test)]
mod tests {
    #[test]
    fn sprite_ids_name_their_files() {
        assert_eq!(
            super::sprite_path("minecraft:icon/checkmark"),
            "minecraft:gui/sprites/icon/checkmark.png"
        );
        assert_eq!(
            super::sprite_path("hud/heart/full"),
            "minecraft:gui/sprites/hud/heart/full.png"
        );
    }
}
