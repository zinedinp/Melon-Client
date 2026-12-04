//! Controller and keyboard glyphs and controller pictures, embedded.
//!
//! - **Files:** One PNG-8 per button, per controller set:
//!   `assets/controller/<set>/<size>/<name>.png`. A press animation is a
//!   strip in one file with its `.png.mcmeta`.
//! - **`set.json`:** Each set's file names its parent, its picture in
//!   `previews/`, and which sprite shows which button.
//! - **Lookup:** Every lookup walks a set's parents and ends in `common`.
//! - **Atlas:** [`Atlas`] packs what is in use into one image.
//!
//! Sets are named as `automatix::Family::glyph_set` names them. The art
//! and the tools that cut it are in `art/controller/` and
//! `tools/make_glyphs.py`.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use image::RgbaImage;
use miraculix::cast::Cast;
use serde::Deserialize;

/// Every file under `assets/controller/`, by its path there.
static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/glyph_files.rs"));

/// The set every lookup ends in: paddles, gyro, touchpad gestures.
pub const COMMON: &str = "common";
/// Keys, by their vanilla names after `key.keyboard.`, and the mouse.
pub const KEYBOARD: &str = "keyboard";
/// Pads no other set knows: face buttons by position.
pub const GENERIC: &str = "generic";

/// A glyph's size: about 14 pixels, or about 12 for running text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Large,
    Small,
}

impl Size {
    const fn dir(self) -> &'static str {
        match self {
            Self::Large => "large",
            Self::Small => "small",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct SetInfo {
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    buttons: HashMap<String, String>,
}

/// The embedded sets and files.
pub struct Catalog {
    sets: HashMap<String, SetInfo>,
    files: HashMap<&'static str, &'static [u8]>,
}

impl Catalog {
    /// The one catalog, read on first use.
    #[must_use]
    pub fn get() -> &'static Self {
        static CATALOG: OnceLock<Catalog> = OnceLock::new();
        CATALOG.get_or_init(|| {
            let files: HashMap<_, _> = FILES.iter().copied().collect();
            let sets = files
                .iter()
                .filter_map(|(path, bytes)| {
                    let set = path.strip_suffix("/set.json")?;
                    Some((set.to_owned(), serde_json::from_slice(bytes).ok()?))
                })
                .collect();
            Self { sets, files }
        })
    }

    #[must_use]
    pub fn has_set(&self, set: &str) -> bool {
        self.sets.contains_key(set)
    }

    /// `set` and its parents, nearest first, then [`COMMON`]; sets it does
    /// not have are left out.
    #[must_use]
    pub fn chain<'a>(&'a self, set: &'a str) -> Vec<&'a str> {
        let mut chain = Vec::new();
        let mut next = Some(set);
        while let Some(name) = next {
            // A loop in a pack's parents ends at the first repeat.
            if chain.contains(&name) || name == COMMON {
                break;
            }
            let Some(info) = self.sets.get(name) else {
                break;
            };
            chain.push(name);
            next = info.parent.as_deref();
        }
        if self.sets.contains_key(COMMON) {
            chain.push(COMMON);
        }
        chain
    }

    /// The sprite name `set` shows for `button` (an `automatix::Button`
    /// name, or `left_trigger`/`right_trigger`).
    #[must_use]
    pub fn sprite_for(&self, set: &str, button: &str) -> Option<&str> {
        self.chain(set)
            .into_iter()
            .find_map(|s| self.sets.get(s)?.buttons.get(button))
            .map(String::as_str)
    }

    /// The file of sprite `name` in `set` or the nearest set it inherits
    /// from; a small one missing falls back to the large one.
    #[must_use]
    pub fn path(&self, set: &str, name: &str, size: Size) -> Option<&'static str> {
        self.chain(set).into_iter().find_map(|s| {
            [size, Size::Large]
                .into_iter()
                .find_map(|z| self.key(&format!("{s}/{}/{name}.png", z.dir())))
        })
    }

    /// The file showing `button` on `set`'s controller.
    #[must_use]
    pub fn button(&self, set: &str, button: &str, size: Size) -> Option<&'static str> {
        self.path(set, self.sprite_for(set, button)?, size)
    }

    /// The picture of `set`'s controller.
    #[must_use]
    pub fn preview(&self, set: &str) -> Option<&'static str> {
        self.chain(set)
            .into_iter()
            .find_map(|s| self.sets.get(s)?.preview.as_deref())
            .and_then(|name| self.key(&format!("previews/{name}.png")))
    }

    /// The embedded file's path as stored, if there is one.
    fn key(&self, path: &str) -> Option<&'static str> {
        self.files.get_key_value(path).map(|(k, _)| *k)
    }

    #[must_use]
    pub fn bytes(&self, path: &str) -> Option<&'static [u8]> {
        self.files.get(path).copied()
    }

    /// A press animation's frame height; `None` for a still.
    #[must_use]
    pub fn frame_height(&self, path: &str) -> Option<u32> {
        let meta: serde_json::Value =
            serde_json::from_slice(self.bytes(&format!("{path}.mcmeta"))?).ok()?;
        meta.get("animation")?
            .get("height")?
            .as_u64()?
            .try_into()
            .ok()
    }

    /// Every still `set` can show, nearest set first for each name, and its
    /// picture: what an atlas for it holds. With `presses`, the press
    /// animations too.
    #[must_use]
    pub fn sprites(&self, set: &str, presses: bool) -> Vec<&'static str> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for s in self.chain(set) {
            let prefix = format!("{s}/");
            let mut own: Vec<&'static str> = self
                .files
                .keys()
                .copied()
                .filter(|p| p.starts_with(&prefix) && is_png(p))
                .filter(|p| presses || !p.ends_with("_press.png"))
                .collect();
            own.sort_unstable();
            for path in own {
                // `<set>/<size>/<name>.png`: the nearest set's wins.
                if seen.insert(&path[s.len()..]) {
                    out.push(path);
                }
            }
        }
        out.extend(self.preview(set));
        out
    }
}

fn is_png(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// A PNG as RGBA; `None` when it does not decode.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<RgbaImage> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()
        .map(|image| image.to_rgba8())
}

/// Sprites packed into one image, a pixel apart.
pub struct Atlas {
    pub image: RgbaImage,
    /// Each sprite's place: x, y, width, height in pixels.
    pub places: HashMap<&'static str, [u32; 4]>,
}

impl Atlas {
    /// `paths` packed in shelves, tallest first, into a power-of-two
    /// image. `load` gives a resource pack's own PNG for a path, `None`
    /// for the embedded one; paths that decode to nothing are left out.
    #[must_use]
    pub fn pack(paths: &[&'static str], load: &dyn Fn(&str) -> Option<Vec<u8>>) -> Self {
        let catalog = Catalog::get();
        let mut images: Vec<(&'static str, RgbaImage)> = paths
            .iter()
            .filter_map(|&path| {
                let bytes = load(path).or_else(|| catalog.bytes(path).map(<[u8]>::to_vec))?;
                Some((path, decode(&bytes)?))
            })
            .collect();
        images.sort_by(|a, b| b.1.height().cmp(&a.1.height()).then(a.0.cmp(b.0)));
        let area: u32 = images
            .iter()
            .map(|(_, i)| (i.width() + 1) * (i.height() + 1))
            .sum();
        let widest = images.iter().map(|(_, i)| i.width() + 1).max().unwrap_or(1);
        // A square holding the area a third over, at least as wide as the
        // widest sprite.
        let side = (f64::from(area) * 1.33).sqrt();
        let width = widest
            .max(side.ceil().saturating_as::<u32>())
            .next_power_of_two();
        let mut places = HashMap::new();
        let (mut x, mut y, mut shelf) = (0, 0, 0);
        for (path, image) in &images {
            let (w, h) = (image.width(), image.height());
            if x + w > width {
                x = 0;
                y += shelf + 1;
                shelf = 0;
            }
            places.insert(*path, [x, y, w, h]);
            x += w + 1;
            shelf = shelf.max(h);
        }
        let height = (y + shelf).max(1).next_power_of_two();
        let mut atlas = RgbaImage::new(width, height);
        for (path, image) in &images {
            let [px, py, ..] = places[path];
            image::imageops::replace(&mut atlas, image, i64::from(px), i64::from(py));
        }
        Self {
            image: atlas,
            places,
        }
    }

    /// A sprite's place as texture coordinates: `[u0, v0, u1, v1]`.
    #[must_use]
    pub fn uv(&self, path: &str) -> Option<[f32; 4]> {
        let [left, top, width, height] = *self.places.get(path)?;
        let share = |pixels: u32, of: u32| pixels.nearest_as::<f32>() / of.nearest_as::<f32>();
        let (across, down) = (self.image.width(), self.image.height());
        Some([
            share(left, across),
            share(top, down),
            share(left + width, across),
            share(top + height, down),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_set_ends_in_common_and_inherits() {
        let catalog = Catalog::get();
        assert_eq!(catalog.chain("ps5"), ["ps5", "ps4", COMMON]);
        assert_eq!(catalog.chain("nonsense"), [COMMON]);
        // The DualSense has its own cross; the PS3 takes the PS4's.
        assert_eq!(
            catalog.button("ps5", "south", Size::Large),
            Some("ps5/large/cross.png")
        );
        assert_eq!(
            catalog.button("ps3", "south", Size::Large),
            Some("ps4/large/cross.png")
        );
        assert_eq!(
            catalog.button("ps3", "back", Size::Large),
            Some("ps3/large/select.png")
        );
        // Paddles come from `common`.
        assert_eq!(
            catalog.button("xbox_elite", "right_paddle1", Size::Large),
            Some("common/large/p1.png")
        );
    }

    #[test]
    fn small_falls_back_to_large_and_pictures_inherit() {
        let catalog = Catalog::get();
        assert_eq!(
            catalog.button("xbox_one", "left_shoulder", Size::Small),
            Some("xbox_one/large/lb.png")
        );
        assert_eq!(
            catalog.preview("xbox_one"),
            Some("previews/xbox_one_white.png")
        );
        assert_eq!(catalog.preview("ps3"), Some("previews/dualshock3_navy.png"));
        assert_eq!(catalog.frame_height("xbox_one/large/a_press.png"), Some(16));
        assert_eq!(catalog.frame_height("xbox_one/large/a.png"), None);
    }

    #[test]
    fn every_file_decodes_and_every_mapped_button_has_a_sprite() {
        let catalog = Catalog::get();
        for (path, bytes) in FILES {
            if is_png(path) {
                assert!(decode(bytes).is_some(), "{path}");
            }
        }
        // Every pad set shows every button its parents and `common` map.
        for set in catalog
            .sets
            .keys()
            .filter(|s| *s != COMMON && *s != KEYBOARD)
        {
            for s in catalog.chain(set) {
                for button in catalog.sets[s].buttons.keys() {
                    assert!(
                        catalog.button(set, button, Size::Large).is_some(),
                        "{set}: {button}"
                    );
                }
            }
            assert!(catalog.preview(set).is_some(), "{set} has no picture");
        }
    }

    #[test]
    fn an_atlas_holds_every_sprite_apart() {
        let catalog = Catalog::get();
        let paths = catalog.sprites("xbox_one", false);
        assert!(paths.contains(&"xbox_one/large/a.png"));
        assert!(paths.contains(&"common/large/gyro.png"));
        assert!(!paths.iter().any(|p| p.ends_with("_press.png")));
        let atlas = Atlas::pack(&paths, &|_| None);
        assert_eq!(atlas.places.len(), paths.len());
        assert!(atlas.image.width() <= 256 && atlas.image.height() <= 256);
        let rects: Vec<_> = atlas.places.values().collect();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{a:?} {b:?}");
            }
        }
    }
}
