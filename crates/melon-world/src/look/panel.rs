//! `data/<ns>/look_panel.json`: where the panel sits and which config options
//! steer it, read live.

use miraculix::cast::Cast;
use pumpkin_mod::config::Value as OptionValue;
use serde_json::Value;

/// Where the panel hangs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    #[default]
    Top,
    TopRight,
}

impl Anchor {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "top_left" => Some(Self::TopLeft),
            "top" => Some(Self::Top),
            "top_right" => Some(Self::TopRight),
            _ => None,
        }
    }
}

/// The panel as it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub visible: bool,
    pub anchor: Anchor,
    pub x: f32,
    pub y: f32,
    /// 0.5 to 2.
    pub scale: f32,
    /// Ask the server for its lines.
    pub server: bool,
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
        }
    }
}

/// The panel file: fixed fields and the options that override them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelSpec {
    base: Panel,
    /// The mod whose options `options` names.
    owner: Option<String>,
    visible: Option<String>,
    anchor: Option<String>,
    scale: Option<String>,
    server: Option<String>,
}

impl PanelSpec {
    /// A panel file of mod `owner`.
    #[must_use]
    pub fn parse(owner: &str, json: &Value) -> Self {
        let number = |key: &str, default: f32| {
            json.get(key)
                .and_then(Value::as_f64)
                .map_or(default, |n| n.clamp(-1000.0, 1000.0).nearest_as::<f32>())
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
            },
            owner: Some(owner.to_owned()),
            visible: option("visible"),
            anchor: option("anchor"),
            scale: option("scale"),
            server: option("server"),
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
        if let Some(OptionValue::Bool(on)) = read(&self.visible) {
            panel.visible = on;
        }
        if let Some(OptionValue::Text(anchor)) = read(&self.anchor)
            && let Some(anchor) = Anchor::parse(&anchor)
        {
            panel.anchor = anchor;
        }
        if let Some(OptionValue::Float(scale)) = read(&self.scale) {
            panel.scale = scale.nearest_as::<f32>().clamp(0.5, 2.0);
        }
        if let Some(OptionValue::Bool(on)) = read(&self.server) {
            panel.server = on;
        }
        panel
    }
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
}
