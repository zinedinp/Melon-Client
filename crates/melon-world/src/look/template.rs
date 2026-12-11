//! A rule's lines with `{"value": ...}` filled in from the target's sources.

use super::element::{Element, Line, parse_element};
use super::sources::{SourceValue, Sources};
use melon_protocol::component::{Component, Contents};
use serde_json::{Map, Value};

/// Marks where a component source goes in a decoded text.
const MARK: char = '\u{1}';

/// The elements of `template` (`[element, ...]`) for `sources`. An element
/// whose `if` fails or that needs a missing source is left out.
#[must_use]
pub fn fill_line(template: &Value, sources: &Sources) -> Line {
    let Some(elements) = template.as_array() else {
        return Line::new();
    };
    elements
        .iter()
        .filter_map(|element| fill_element(element, sources))
        .collect()
}

fn fill_element(template: &Value, sources: &Sources) -> Option<Element> {
    let mut object = template.as_object()?.clone();
    if let Some(condition) = object.remove("if")
        && !sources.check(condition.as_str()?)
    {
        return None;
    }
    let mut parts = Vec::new();
    let filled = fill(&Value::Object(object), sources, &mut parts)?;
    let mut element = parse_element(&filled)?;
    if !parts.is_empty() {
        match &mut element {
            Element::Text(text)
            | Element::Progress {
                text: Some(text), ..
            } => put_parts(text, &parts),
            _ => {}
        }
    }
    Some(element)
}

/// `value` with every `{"value": ...}` replaced; component sources become
/// marks, indexing `parts`. `None` when a source is missing.
fn fill(value: &Value, sources: &Sources, parts: &mut Vec<Component>) -> Option<Value> {
    match value {
        Value::Object(object) if object.contains_key("value") => resolve(object, sources, parts),
        Value::Object(object) => {
            let mut out = Map::new();
            for (key, item) in object {
                out.insert(key.clone(), fill(item, sources, parts)?);
            }
            Some(Value::Object(out))
        }
        Value::Array(items) => items
            .iter()
            .map(|item| fill(item, sources, parts))
            .collect::<Option<_>>()
            .map(Value::Array),
        other => Some(other.clone()),
    }
}

/// One `{"value": "<source>", "of": "<source>", "format": "percent"}`.
fn resolve(
    object: &Map<String, Value>,
    sources: &Sources,
    parts: &mut Vec<Component>,
) -> Option<Value> {
    let source = sources.get(object.get("value")?.as_str()?)?;
    let value = match object.get("of").and_then(Value::as_str) {
        Some(of) => {
            let total = sources.get(of)?.number().filter(|t| *t > 0.0)?;
            Value::from((source.number()? / total).clamp(0.0, 1.0))
        }
        None => match source {
            SourceValue::Json(value) => value.clone(),
            SourceValue::Component(component) => {
                parts.push(component.clone());
                Value::String(format!("{MARK}{}{MARK}", parts.len() - 1))
            }
        },
    };
    if object.get("format").and_then(Value::as_str) == Some("percent") {
        let share = value.as_f64()?;
        return Some(Value::String(format!("{}%", (share * 100.0).round())));
    }
    Some(value)
}

/// Swaps the marks in `text` for their components.
fn put_parts(text: &mut Component, parts: &[Component]) {
    if let Contents::Text(plain) = text.contents.as_ref()
        && let Some(index) = plain.strip_prefix(MARK).and_then(|s| s.strip_suffix(MARK))
        && let Some(part) = index.parse::<usize>().ok().and_then(|i| parts.get(i))
    {
        let extra = std::mem::take(&mut text.extra);
        let style = text.style.clone();
        *text = part.clone();
        if style.as_ref() != &melon_protocol::component::Style::default() {
            text.style = style;
        }
        text.extra.extend(extra);
    }
    if let Contents::Translatable { args, .. } = text.contents.as_mut() {
        for arg in args.iter_mut() {
            put_parts(arg, parts);
        }
    }
    for sibling in &mut text.extra {
        put_parts(sibling, parts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sources() -> Sources {
        let mut sources = Sources::default();
        sources.set("block.age", 3);
        sources.set("block.age.max", 6);
        sources.set("harvest.ok", false);
        sources.set_component("target.name", Component::text("Bob"));
        sources
    }

    #[test]
    fn shares_percentages_and_conditions() {
        let line = fill_line(
            &json!([
                {"progress": {"value": "block.age", "of": "block.age.max"}},
                {"text": {"translate": "g", "with": [{"value": "block.age", "of": "block.age.max", "format": "percent"}]}},
                {"text": "no", "if": "harvest.ok"},
                {"text": "yes", "if": "!harvest.ok"},
                {"item": {"value": "harvest.tool"}},
            ]),
            &sources(),
        );
        assert_eq!(line.len(), 3);
        assert!(
            matches!(line[0], Element::Progress { fraction, .. } if (fraction - 0.5).abs() < 1e-6)
        );
        assert_eq!(
            line[1],
            Element::Text(Component::translatable("g", vec![Component::text("50%")]))
        );
        assert_eq!(line[2], Element::Text(Component::text("yes")));
    }

    #[test]
    fn a_component_source_keeps_its_component() {
        let line = fill_line(
            &json!([{"text": {"translate": "hi", "with": [{"value": "target.name"}]}}]),
            &sources(),
        );
        assert_eq!(
            line,
            [Element::Text(Component::translatable(
                "hi",
                vec![Component::text("Bob")]
            ))]
        );
        let line = fill_line(&json!([{"text": {"value": "target.name"}}]), &sources());
        assert_eq!(line, [Element::Text(Component::text("Bob"))]);
    }

    #[test]
    fn element_conditions_compare_and_icons_fill() {
        let line = fill_line(
            &json!([
                {"icon": "minecraft:icon/checkmark", "if": "harvest.ok"},
                {"icon": "minecraft:pending_invite/reject", "if": "!harvest.ok && block.age < block.age.max"},
                {"text": "half", "if": "block.age == 3 || missing"},
                {"text": "named", "if": "target.name != 'Alice'"},
                {"text": "never", "if": "block.age >"},
                {"icon": {"value": "block.texture"}},
            ]),
            &sources(),
        );
        assert_eq!(
            line,
            [
                Element::Icon("minecraft:pending_invite/reject".into()),
                Element::Text(Component::text("half")),
                Element::Text(Component::text("named")),
            ]
        );
    }
}
