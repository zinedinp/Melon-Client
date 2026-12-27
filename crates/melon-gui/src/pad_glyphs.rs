//! Controller glyphs and pictures on screen.
//!
//! One atlas holds the glyph sets of the controllers connected and the
//! keyboard's (`melon_base::glyphs`); a set no connected controller needs
//! is not loaded. A resource pack's own sprites replace the embedded ones,
//! at `melon:gui/sprites/controller/<set>/<size>/<name>.png`.

use std::cell::RefCell;
use std::collections::HashMap;

use melon_assets::assets::{Assets, packs};
use melon_base::gfx::TextureId;
pub use melon_base::glyphs::Size;
use melon_base::glyphs::{Atlas, Catalog, KEYBOARD};
use melon_render::Resources;
use miraculix::cast::Cast;

use crate::sprite::GuiSprite;

/// The highest a hint's glyph is drawn: the large face buttons' height.
const HINT_HEIGHT: f32 = 14.0;

/// A sprite of the atlas and its size in pixels.
#[derive(Clone, Copy)]
pub struct Glyph {
    pub sprite: GuiSprite,
    pub width: f32,
    pub height: f32,
}

/// The atlas of the glyph sets in use.
#[derive(Default)]
pub struct PadGlyphs {
    texture: Option<TextureId>,
    places: HashMap<&'static str, ([f32; 4], [u32; 2])>,
    /// The sets in the atlas, sorted.
    loaded: Vec<String>,
    /// The set whose glyphs show: the controller last used, or the one the
    /// player chose. `None` while the keyboard is in use.
    pub active: Option<String>,
    /// The large glyphs the hints asked for, by set and button: found once, not
    /// every frame.
    hints: RefCell<HashMap<String, HashMap<&'static str, Option<Glyph>>>>,
}

impl PadGlyphs {
    /// Packs the atlas for `sets` and the keyboard, unless it holds just
    /// them already; the old atlas is freed.
    pub fn load(&mut self, renderer: &mut dyn Resources, assets: &Assets, sets: &[String]) {
        let mut wanted: Vec<String> = sets.to_vec();
        wanted.push(KEYBOARD.to_owned());
        wanted.sort();
        wanted.dedup();
        if wanted == self.loaded && self.texture.is_some() {
            return;
        }
        let catalog = Catalog::get();
        let mut paths: Vec<&'static str> = wanted
            .iter()
            .flat_map(|s| catalog.sprites(s, false))
            .collect();
        paths.sort_unstable();
        paths.dedup();
        let root = assets.root().to_path_buf();
        let stack = packs::active();
        let pack_sprite = |path: &str| {
            let texture = format!("textures/gui/sprites/controller/{path}");
            stack.find(&root, "melon", &texture).map(|(bytes, _)| bytes)
        };
        let atlas = Atlas::pack(&paths, &pack_sprite);
        self.release(renderer);
        match renderer.load_texture(&atlas.image) {
            Ok(texture) => {
                self.texture = Some(texture);
                self.places = atlas
                    .places
                    .iter()
                    .filter_map(|(&path, &[_, _, w, h])| Some((path, (atlas.uv(path)?, [w, h]))))
                    .collect();
                self.loaded = wanted;
            }
            Err(e) => melon_base::warn!("Controller glyphs not loaded: {e:#}"),
        }
    }

    /// Frees the atlas; nothing draws until the next [`Self::load`].
    pub fn release(&mut self, renderer: &mut dyn Resources) {
        if let Some(texture) = self.texture.take() {
            renderer.free_texture(texture);
        }
        self.places.clear();
        self.loaded.clear();
        self.hints.borrow_mut().clear();
    }

    /// The sets in the atlas, keyboard included.
    #[must_use]
    pub fn loaded(&self) -> &[String] {
        &self.loaded
    }

    /// The sprite of a file of `melon_base::glyphs`.
    #[must_use]
    pub fn sprite(&self, path: &str) -> Option<Glyph> {
        let texture = self.texture?;
        let &(uv, [w, h]) = self.places.get(path)?;
        Some(Glyph {
            sprite: GuiSprite::from(texture).within(uv),
            width: w.nearest_as::<f32>(),
            height: h.nearest_as::<f32>(),
        })
    }

    /// The glyph of `button` (`south`, `left_trigger`, ...) on `set`'s
    /// controller.
    #[must_use]
    pub fn button(&self, set: &str, button: &str, size: Size) -> Option<Glyph> {
        self.sprite(Catalog::get().button(set, button, size)?)
    }

    /// [`Self::button`] at the large size, remembered: for what is drawn every
    /// frame (`crate::widgets::pad_hints`). A glyph higher than the face buttons'
    /// (the d-pad's, drawn at twice their size) is halved to sit in a line of text
    /// with them.
    #[must_use]
    pub fn hint(&self, set: &str, button: &'static str) -> Option<Glyph> {
        let mut hints = self.hints.borrow_mut();
        if !hints.contains_key(set) {
            hints.insert(set.to_owned(), HashMap::new());
        }
        *hints.get_mut(set)?.entry(button).or_insert_with(|| {
            let mut glyph = self.button(set, button, Size::Large)?;
            while glyph.height > HINT_HEIGHT {
                glyph.width /= 2.0;
                glyph.height /= 2.0;
            }
            Some(glyph)
        })
    }

    /// The glyph of a keyboard key by its vanilla name (`key.keyboard.e`)
    /// or a mouse button (`key.mouse.left`).
    #[must_use]
    pub fn key(&self, name: &str, size: Size) -> Option<Glyph> {
        let sprite = match name {
            "key.mouse.left" => "mouse_left",
            "key.mouse.right" => "mouse_right",
            "key.mouse.middle" => "mouse_middle",
            other => other.strip_prefix("key.keyboard.")?,
        };
        self.sprite(Catalog::get().path(KEYBOARD, sprite, size)?)
    }

    /// The picture of `set`'s controller.
    #[must_use]
    pub fn preview(&self, set: &str) -> Option<Glyph> {
        self.sprite(Catalog::get().preview(set)?)
    }
}
