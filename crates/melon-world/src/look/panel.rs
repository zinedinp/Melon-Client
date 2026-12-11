//! `data/<ns>/look_panel.json`: where the panel sits, how it looks and which
//! config options steer it, read live.

use miraculix::cast::Cast;
use pumpkin_mod::config::Value as OptionValue;
use serde_json::Value;

/// Where the panel hangs: a corner, an edge's middle or the centre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    #[default]
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// Where along one axis: the start, the middle or the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Start,
    Middle,
    End,
}

impl Anchor {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "top_left" => Self::TopLeft,
            "top" => Self::Top,
            "top_right" => Self::TopRight,
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            "bottom_left" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            "bottom_right" => Self::BottomRight,
            _ => return None,
        })
    }

    /// Where it sits across, then down.
    #[must_use]
    pub const fn sides(self) -> (Side, Side) {
        use Side::{End, Middle, Start};
        match self {
            Self::TopLeft => (Start, Start),
            Self::Top => (Middle, Start),
            Self::TopRight => (End, Start),
            Self::Left => (Start, Middle),
            Self::Center => (Middle, Middle),
            Self::Right => (End, Middle),
            Self::BottomLeft => (Start, End),
            Self::Bottom => (Middle, End),
            Self::BottomRight => (End, End),
        }
    }
}

/// The panel as it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub visible: bool,
    pub anchor: Anchor,
    /// Offset from the anchor, in GUI pixels: inwards from an edge, right and
    /// down from a middle.
    pub x: f32,
    pub y: f32,
    /// 0.5 to 2.
    pub scale: f32,
    /// Ask the server for its lines.
    pub server: bool,
    /// The box background's opacity, 0 to 255.
    pub background_alpha: u8,
    /// Sneaking counts as holding the details key.
    pub details_sneak: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            visible: true,
            anchor: Anchor::Top,
            x: 0.0,
            y: 4.0,
            scale: 1.0,
            server: true,
            background_alpha: u8::MAX,
            details_sneak: false,
        }
    }
}

/// The options that override the panel file's fields, by field.
#[derive(Clone, Debug, Default, PartialEq)]
struct Options {
    visible: Option<String>,
    anchor: Option<String>,
    x: Option<String>,
    y: Option<String>,
    scale: Option<String>,
    server: Option<String>,
    background_alpha: Option<String>,
    details_sneak: Option<String>,
}

/// The panel file: fixed fields and the options that override them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelSpec {
    base: Panel,
    /// The mod whose options `options` names.
    owner: Option<String>,
    options: Options,
}

/// Offsets past this many GUI pixels are cut.
const MAX_OFFSET: f64 = 1000.0;

impl PanelSpec {
    /// A panel file of mod `owner`.
    #[must_use]
    pub fn parse(owner: &str, json: &Value) -> Self {
        let number = |key: &str, default: f32| {
            json.get(key).and_then(Value::as_f64).map_or(default, |n| {
                n.clamp(-MAX_OFFSET, MAX_OFFSET).nearest_as::<f32>()
            })
        };
        let options = json.get("options");
        let option = |key: &str| {
            options
                .and_then(|o| o.get(key))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let defaults = Panel::default();
        Self {
            base: Panel {
                visible: true,
                anchor: json
                    .get("anchor")
                    .and_then(Value::as_str)
                    .and_then(Anchor::parse)
                    .unwrap_or_default(),
                x: number("x", defaults.x),
                y: number("y", defaults.y),
                scale: number("scale", 1.0).clamp(0.5, 2.0),
                server: json.get("server").and_then(Value::as_bool).unwrap_or(true),
                background_alpha: json
                    .get("background_alpha")
                    .and_then(Value::as_f64)
                    .map_or(defaults.background_alpha, alpha),
                details_sneak: json
                    .get("details_sneak")
                    .and_then(Value::as_bool)
                    .unwrap_or(defaults.details_sneak),
            },
            owner: Some(owner.to_owned()),
            options: Options {
                visible: option("visible"),
                anchor: option("anchor"),
                x: option("x"),
                y: option("y"),
                scale: option("scale"),
                server: option("server"),
                background_alpha: option("background_alpha"),
                details_sneak: option("details_sneak"),
            },
        }
    }

    /// The fixed fields with the current option values over them.
    #[must_use]
    pub fn resolve(&self) -> Panel {
        let mut panel = self.base;
        let Some(owner) = &self.owner else {
            return panel;
        };
        let read = |option: &Option<String>| {
            option
                .as_deref()
                .and_then(|id| pumpkin_mod::live::value(owner, id))
        };
        let number = |option: &Option<String>| match read(option)? {
            OptionValue::Int(n) => Some(n.nearest_as::<f64>()),
            OptionValue::Float(n) if n.is_finite() => Some(n),
            _ => None,
        };
        let options = &self.options;
        if let Some(OptionValue::Bool(on)) = read(&options.visible) {
            panel.visible = on;
        }
        if let Some(OptionValue::Text(anchor)) = read(&options.anchor)
            && let Some(anchor) = Anchor::parse(&anchor)
        {
            panel.anchor = anchor;
        }
        if let Some(x) = number(&options.x) {
            panel.x = x.clamp(-MAX_OFFSET, MAX_OFFSET).nearest_as::<f32>();
        }
        if let Some(y) = number(&options.y) {
            panel.y = y.clamp(-MAX_OFFSET, MAX_OFFSET).nearest_as::<f32>();
        }
        if let Some(scale) = number(&options.scale) {
            panel.scale = scale.nearest_as::<f32>().clamp(0.5, 2.0);
        }
        if let Some(OptionValue::Bool(on)) = read(&options.server) {
            panel.server = on;
        }
        if let Some(value) = number(&options.background_alpha) {
            panel.background_alpha = alpha(value);
        }
        if let Some(OptionValue::Bool(on)) = read(&options.details_sneak) {
            panel.details_sneak = on;
        }
        panel
    }
}

/// 0 to 255.
fn alpha(value: f64) -> u8 {
    value.clamp(0.0, 255.0).round().saturating_as::<u8>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn options_override_the_file() {
        let spec = PanelSpec::parse(
            "panel_t",
            &json!({"anchor": "top_left", "scale": 9, "options": {"visible": "on", "anchor": "where"}}),
        );
        assert_eq!(spec.resolve().anchor, Anchor::TopLeft);
        assert!((spec.resolve().scale - 2.0).abs() < f32::EPSILON);
        pumpkin_mod::live::publish(
            "panel_t",
            pumpkin_mod::config::Values::from([
                ("on".to_owned(), OptionValue::Bool(false)),
                ("where".to_owned(), OptionValue::Text("top_right".into())),
            ]),
        );
        let panel = spec.resolve();
        assert!(!panel.visible);
        assert_eq!(panel.anchor, Anchor::TopRight);
    }

    #[test]
    fn every_anchor_offset_alpha_and_details_read() {
        for (text, anchor) in [
            ("top_left", Anchor::TopLeft),
            ("top", Anchor::Top),
            ("top_right", Anchor::TopRight),
            ("left", Anchor::Left),
            ("center", Anchor::Center),
            ("right", Anchor::Right),
            ("bottom_left", Anchor::BottomLeft),
            ("bottom", Anchor::Bottom),
            ("bottom_right", Anchor::BottomRight),
        ] {
            let spec = PanelSpec::parse("panel_a", &json!({ "anchor": text }));
            assert_eq!(spec.resolve().anchor, anchor, "{text}");
        }
        assert_eq!(Anchor::BottomRight.sides(), (Side::End, Side::End));
        assert_eq!(Anchor::Left.sides(), (Side::Start, Side::Middle));
        let spec = PanelSpec::parse(
            "panel_b",
            &json!({
                "anchor": "nowhere", "x": 5, "y": -3, "background_alpha": 999, "details_sneak": true,
                "options": {"x": "px", "background_alpha": "alpha", "details_sneak": "sneak"}
            }),
        );
        let panel = spec.resolve();
        assert_eq!(panel.anchor, Anchor::Top);
        assert!((panel.x - 5.0).abs() < f32::EPSILON && (panel.y + 3.0).abs() < f32::EPSILON);
        assert_eq!(panel.background_alpha, 255);
        assert!(panel.details_sneak);
        pumpkin_mod::live::publish(
            "panel_b",
            pumpkin_mod::config::Values::from([
                ("px".to_owned(), OptionValue::Int(12)),
                ("alpha".to_owned(), OptionValue::Float(127.6)),
                ("sneak".to_owned(), OptionValue::Bool(false)),
            ]),
        );
        let panel = spec.resolve();
        assert!((panel.x - 12.0).abs() < f32::EPSILON);
        assert_eq!(panel.background_alpha, 128);
        assert!(!panel.details_sneak);
        assert_eq!(Panel::default().background_alpha, 255);
    }
}
