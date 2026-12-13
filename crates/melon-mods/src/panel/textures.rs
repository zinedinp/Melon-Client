//! The sprites and textures panels name, loaded on the main thread the
//! first time a panel shows them.

use melon_assets::assets::Assets;
use melon_base::gfx::quad::DrawList;
use melon_gui::sprite::GuiSprite;
use melon_render::Resources;
use rustc_hash::FxHashMap;

/// By the id a panel names them with; `None` for one that failed to load.
#[derive(Default)]
pub struct PanelTextures {
    by_id: FxHashMap<String, Option<GuiSprite>>,
}

impl PanelTextures {
    /// Loads the ids in `wanted` not tried yet; missing ones are warned about once.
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
            let sprite = GuiSprite::try_load(renderer, assets, &texture_path(id))
                .inspect_err(|e| melon_base::warn!("Client mod panel: {e}"))
                .ok();
            self.by_id.insert(id.to_owned(), sprite);
        }
    }

    /// Forgets every texture, for a resource reload.
    pub fn clear(&mut self) {
        self.by_id.clear();
    }

    /// A GUI sprite over `x, y, w, h`.
    pub(crate) fn sprite(&self, list: &mut DrawList, id: &str, [x, y, w, h]: [f32; 4]) {
        if let Some(Some(sprite)) = self.by_id.get(id) {
            sprite.draw(list, x, y, w, h);
        }
    }

    /// A sprite over `x, y, w, h`, multiplied by `color`.
    pub(crate) fn tinted(
        &self,
        list: &mut DrawList,
        id: &str,
        [x, y, w, h]: [f32; 4],
        color: [f32; 4],
    ) {
        if let Some(Some(sprite)) = self.by_id.get(id) {
            sprite.draw_tinted(list, x, y, w, h, color);
        }
    }

    /// `[u0, v0, u1, v1]` of a sprite or texture over `x, y, w, h`.
    pub(crate) fn part(&self, list: &mut DrawList, id: &str, [x, y, w, h]: [f32; 4], uv: [f32; 4]) {
        if let Some(Some(sprite)) = self.by_id.get(id) {
            sprite.within(uv).draw(list, x, y, w, h);
        }
    }
}

/// `minecraft:gui/container/furnace.png` stays; a sprite id
/// (`minecraft:container/furnace/lit_progress`) becomes its file.
fn texture_path(id: &str) -> String {
    if std::path::Path::new(id)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return id.to_owned();
    }
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("{namespace}:gui/sprites/{path}.png")
}

#[cfg(test)]
mod tests {
    #[test]
    fn sprite_ids_name_their_files() {
        assert_eq!(
            super::texture_path("minecraft:container/furnace/lit_progress"),
            "minecraft:gui/sprites/container/furnace/lit_progress.png"
        );
        assert_eq!(
            super::texture_path("minecraft:gui/container/furnace.png"),
            "minecraft:gui/container/furnace.png"
        );
    }
}
