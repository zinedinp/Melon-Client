//! The parts of a look panel line, as rules and servers write them
//! (`pumpkin-mod/docs/look-panel.md`).

use melon_protocol::component::{Component, decode};
use miraculix::cast::Cast;
use serde_json::Value;

/// Most items one `items` element shows.
const MAX_ITEMS: usize = 64;
/// Widest `space`, in GUI pixels.
const MAX_SPACE: u32 = 200;

/// An item and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRef {
    pub id: String,
    pub count: u32,
}

/// One part of a line.
#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    Text(Component),
    Item(ItemRef),
    Items {
        items: Vec<ItemRef>,
        columns: u32,
    },
    Progress {
        fraction: f32,
        text: Option<Component>,
        /// ARGB.
        color: Option<u32>,
    },
    Hearts {
        value: f32,
        max: f32,
    },
    Space(u32),
    /// A GUI sprite id (`minecraft:icon/checkmark`), drawn 9x9.
    Icon(String),
}

/// Elements left to right.
pub type Line = Vec<Element>;

/// `[[element, ...], ...]`; lines without a readable element are left out.
#[must_use]
pub fn parse_lines(value: &Value) -> Vec<Line> {
    value.as_array().map_or_default(|lines| {
        lines
            .iter()
            .map(parse_line)
            .filter(|line| !line.is_empty())
            .collect()
    })
}

/// `[element, ...]`; unreadable elements are left out.
#[must_use]
pub fn parse_line(value: &Value) -> Line {
    value
        .as_array()
        .map_or_default(|elements| elements.iter().filter_map(parse_element).collect())
}

/// One element, by the key it has.
#[must_use]
pub fn parse_element(value: &Value) -> Option<Element> {
    let object = value.as_object()?;
    if let Some(text) = object.get("text") {
        if object.contains_key("progress") {
            return progress(value);
        }
        return Some(Element::Text(decode::component(text)));
    }
    if object.contains_key("item") {
        return item_ref(value).map(Element::Item);
    }
    if let Some(items) = object.get("items") {
        let items: Vec<ItemRef> = items
            .as_array()?
            .iter()
            .filter_map(item_ref)
            .take(MAX_ITEMS)
            .collect();
        let columns =
            number(object.get("columns")).map_or(9, |c| c.clamp(1.0, 64.0).saturating_as::<u32>());
        return (!items.is_empty()).then_some(Element::Items { items, columns });
    }
    if object.contains_key("progress") {
        return progress(value);
    }
    if let Some(value) = number(object.get("hearts")) {
        let max = number(object.get("max")).unwrap_or(value);
        return (value >= 0.0 && max > 0.0).then(|| Element::Hearts {
            value: value.nearest_as::<f32>(),
            max: max.nearest_as::<f32>(),
        });
    }
    if let Some(icon) = object.get("icon") {
        return icon
            .as_str()
            .filter(|id| !id.is_empty())
            .map(|id| Element::Icon(id.to_owned()));
    }
    number(object.get("space"))
        .map(|w| Element::Space(w.clamp(0.0, f64::from(MAX_SPACE)).saturating_as::<u32>()))
}

fn progress(value: &Value) -> Option<Element> {
    let fraction = number(value.get("progress"))?
        .clamp(0.0, 1.0)
        .nearest_as::<f32>();
    Some(Element::Progress {
        fraction,
        text: value.get("text").map(decode::component),
        color: value
            .get("color")
            .and_then(Value::as_str)
            .and_then(parse_color),
    })
}

fn item_ref(value: &Value) -> Option<ItemRef> {
    let id = value.get("item")?.as_str()?.to_owned();
    let count = number(value.get("count")).map_or(1, |c| c.clamp(1.0, 1e9).saturating_as::<u32>());
    Some(ItemRef { id, count })
}

/// A finite number.
fn number(value: Option<&Value>) -> Option<f64> {
    value?.as_f64().filter(|n| n.is_finite())
}

/// `#rrggbb` as opaque ARGB.
fn parse_color(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
        .map(|rgb| 0xFF00_0000 | rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_kind_reads() {
        let lines = parse_lines(&json!([
            [{"text": "hi"}, {"item": "minecraft:diamond", "count": 3}, {"space": 4}],
            [{"progress": 1.5, "text": {"translate": "a"}, "color": "#ff0000"}],
            [{"items": [{"item": "minecraft:stone"}], "columns": 0}, {"hearts": 7, "max": 20}],
            [{"nonsense": 1}],
            [{"icon": "minecraft:icon/checkmark"}, {"icon": ""}, {"icon": 3}],
        ]));
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[3], [Element::Icon("minecraft:icon/checkmark".into())]);
        assert_eq!(
            lines[0][1],
            Element::Item(ItemRef {
                id: "minecraft:diamond".into(),
                count: 3
            })
        );
        assert_eq!(lines[0][2], Element::Space(4));
        assert!(
            matches!(lines[1][0], Element::Progress { fraction, color: Some(0xFFFF_0000), .. } if (fraction - 1.0).abs() < f32::EPSILON)
        );
        assert!(
            matches!(&lines[2][0], Element::Items { columns: 1, items } if items[0].count == 1)
        );
        assert!(matches!(lines[2][1], Element::Hearts { value, max } if value > 6.9 && max > 19.9));
    }
}
