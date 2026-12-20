//! `LocatorBar`: a dot for each waypoint the server tracks, where it is from the camera.

use std::collections::{BTreeSet, HashMap};

use super::{HEIGHT, Place, WIDTH, hud_sprite};
use crate::sprite::GuiSprite;
use melon_assets::assets::{Assets, json_resource, namespaces, packs, split_id};
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;
use melon_render::Resources;
use miraculix::cast::Cast;
use serde_json::Value;

/// `LocatorBar.DOT_SIZE`.
const DOT: f32 = 9.0;
/// `LocatorBar.VISIBLE_DEGREE_RANGE`, to each side.
const VISIBLE_DEGREES: f32 = 60.0;
/// `LocatorBar.ARROW_WIDTH` and `ARROW_HEIGHT`.
const ARROW: (f32, f32) = (7.0, 5.0);
/// `WaypointStyleManager`'s directory.
const STYLES: &str = "waypoint_style";
/// `WaypointStyle.DEFAULT_NEAR_DISTANCE` and `DEFAULT_FAR_DISTANCE`.
const DEFAULT_DISTANCES: (u32, u32) = (128, 332);
/// `WaypointStyle.DISTANCE_CODEC`'s largest.
const MAX_DISTANCE: u64 = 60_000_000;

/// `TrackedWaypoint.PitchDirection` of a waypoint off the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Up,
    Down,
}

/// One waypoint as the bar shows it.
#[derive(Clone, Copy, Debug)]
pub struct Dot<'a> {
    /// Degrees right of the camera's yaw; NaN sits in the middle.
    pub angle: f32,
    /// Blocks away, for the style's sprite.
    pub distance: f32,
    pub style: &'a str,
    /// `0xAARRGGBB`.
    pub color: u32,
    pub arrow: Option<Arrow>,
}

/// Whether a waypoint `angle` degrees from the camera's yaw is on the bar.
#[must_use]
pub fn shows(angle: f32) -> bool {
    angle.is_nan() || (angle > -VISIBLE_DEGREES && angle <= VISIBLE_DEGREES)
}

/// `WaypointStyle`, with `S` for its sprites.
#[derive(Debug, PartialEq)]
struct Style<S> {
    near: u32,
    far: u32,
    sprites: Vec<S>,
}

impl Style<String> {
    /// `WaypointStyle.CODEC`; `None` for what it rejects.
    fn parse(json: &Value) -> Option<Self> {
        let distance = |key: &str, default: u32| match json.get(key) {
            None => Some(default),
            Some(value) => value
                .as_u64()
                .filter(|&blocks| blocks <= MAX_DISTANCE)
                .map(Cast::saturating_as::<u32>),
        };
        let near = distance("near_distance", DEFAULT_DISTANCES.0)?;
        let far = distance("far_distance", DEFAULT_DISTANCES.1)?;
        let sprites = json["sprites"]
            .as_array()?
            .iter()
            .map(|id| id.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        (near > 0 && near < far && !sprites.is_empty()).then_some(Self { near, far, sprites })
    }
}

impl<S> Style<S> {
    /// `WaypointStyle.sprite`: the first up close, the last far away, the others between.
    fn sprite(&self, distance: f32) -> Option<&S> {
        let (near, far) = (self.near.nearest_as::<f32>(), self.far.nearest_as::<f32>());
        let last = self.sprites.len() - 1;
        let index = if distance < near || last == 0 {
            0
        } else if distance >= far {
            last
        } else if last == 2 {
            1
        } else {
            let along = (distance - near) / (far - near);
            let between = (last - 1).nearest_as::<f32>();
            1 + (along * between).floor().saturating_as::<usize>()
        };
        self.sprites.get(index)
    }
}

pub struct Sprites {
    background: GuiSprite,
    arrow_up: GuiSprite,
    arrow_down: GuiSprite,
    /// `WaypointStyleManager`'s styles, by their full id.
    styles: HashMap<String, Style<GuiSprite>>,
    /// `WaypointStyleManager.MISSING`'s.
    missing: GuiSprite,
}

impl Sprites {
    /// The bar's sprites and every pack's waypoint styles.
    ///
    /// # Errors
    ///
    /// When a sprite can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let missing = renderer.load_texture(&melon_assets::assets::missing_texture())?;
        let mut uploaded = HashMap::new();
        let mut styles = HashMap::new();
        for id in style_ids(assets) {
            let parsed = json_resource(assets.root(), STYLES, &id)
                .as_ref()
                .and_then(Style::parse);
            let Some(style) = parsed else {
                melon_base::warn!("Waypoint style unreadable: {id}");
                continue;
            };
            let mut sprites = Vec::with_capacity(style.sprites.len());
            for sprite in &style.sprites {
                let (namespace, path) = split_id(sprite);
                let file = format!("{namespace}:gui/sprites/hud/locator_bar_dot/{path}.png");
                let loaded = match uploaded.get(&file) {
                    Some(&loaded) => loaded,
                    None => GuiSprite::load(renderer, assets, &file)?,
                };
                uploaded.insert(file, loaded);
                sprites.push(loaded);
            }
            styles.insert(
                id,
                Style {
                    near: style.near,
                    far: style.far,
                    sprites,
                },
            );
        }
        Ok(Self {
            background: hud_sprite(renderer, assets, "locator_bar_background")?,
            arrow_up: hud_sprite(renderer, assets, "locator_bar_arrow_up")?,
            arrow_down: hud_sprite(renderer, assets, "locator_bar_arrow_down")?,
            styles,
            missing: missing.into(),
        })
    }

    fn dot(&self, dot: &Dot<'_>) -> GuiSprite {
        self.styles
            .get(dot.style)
            .and_then(|style| style.sprite(dot.distance))
            .copied()
            .unwrap_or(self.missing)
    }
}

/// Every `waypoint_style/*.json` of the packs, as ids.
fn style_ids(assets: &Assets) -> BTreeSet<String> {
    let stack = packs::active();
    let mut ids = BTreeSet::new();
    for namespace in namespaces(assets.root()) {
        for path in stack.list(assets.root(), &namespace, STYLES) {
            let name = path
                .strip_prefix(STYLES)
                .and_then(|path| path.strip_prefix('/'))
                .and_then(|path| path.strip_suffix(".json"));
            if let Some(name) = name {
                ids.insert(format!("{namespace}:{name}"));
            }
        }
    }
    ids
}

/// `LocatorBar.extractBackground`.
pub(super) fn draw_background(draw_list: &mut DrawList, sprites: &Sprites, place: Place) {
    sprites
        .background
        .draw(draw_list, place.left, place.top, WIDTH, HEIGHT);
}

/// How far from the middle a dot at `angle` goes, in whole GUI pixels.
fn dot_offset(angle: f32) -> i32 {
    (f64::from(angle) * 173.0 / 2.0 / 60.0)
        .floor()
        .saturating_as::<i32>()
}

/// `LocatorBar.extractRenderState`.
pub(super) fn draw_dots(
    draw_list: &mut DrawList,
    sprites: &Sprites,
    dots: &[Dot<'_>],
    place: Place,
) {
    let middle = ((place.width - DOT) / 2.0).ceil();
    for dot in dots {
        let x = middle + dot_offset(dot.angle).nearest_as::<f32>();
        sprites
            .dot(dot)
            .draw_tinted(draw_list, x, place.top - 2.0, DOT, DOT, argb(dot.color));
        let (sprite, y) = match dot.arrow {
            None => continue,
            Some(Arrow::Up) => (sprites.arrow_up, -6.0),
            Some(Arrow::Down) => (sprites.arrow_down, 6.0),
        };
        sprite.draw(draw_list, x + 1.0, place.top + y, ARROW.0, ARROW.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_styles_sprite_follows_the_distance() {
        let style = Style::parse(&json!({"sprites": ["a", "b", "c", "d"]})).unwrap();
        let at = |distance| style.sprite(distance).unwrap().as_str();
        assert_eq!(
            [0.0, 127.9, 128.0, 229.9, 230.0, 331.9, 332.0].map(at),
            ["a", "a", "b", "b", "c", "c", "d"]
        );
        assert_eq!(at(f32::INFINITY), "d");
        let three = Style::parse(&json!({"near_distance": 1, "sprites": ["a", "b", "c"]})).unwrap();
        assert_eq!(three.sprite(331.0).unwrap(), "b");
        for bad in [
            json!({"sprites": []}),
            json!({"near_distance": 0, "sprites": ["a"]}),
            json!({"near_distance": 332, "sprites": ["a"]}),
        ] {
            assert_eq!(Style::parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn dots_span_the_bar_over_sixty_degrees_a_side() {
        assert_eq!([-59.99, 0.0, 60.0].map(dot_offset), [-87, 0, 86]);
        assert_eq!(dot_offset(f32::NAN), 0);
        assert!(!shows(-60.0) && shows(60.0) && !shows(60.1) && shows(f32::NAN));
    }
}
