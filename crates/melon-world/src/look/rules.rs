//! `data/<ns>/look/*.json`: which lines show for which blocks, fluids and
//! entities.

use super::condition::Condition;
use super::element::Line;
use super::sources::Sources;
use super::template::fill_line;
use pumpkin_data::tag::{RegistryKey, get_tag_ids};
use serde_json::Value;
use std::path::Path;

/// What a rule looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject<'a> {
    Block {
        id: &'a str,
        block: u16,
    },
    /// `fluid` is the number in the fluid registry, for tags.
    Fluid {
        id: &'a str,
        fluid: u16,
    },
    Entity {
        id: &'a str,
        ty: u16,
    },
}

/// One entry of `blocks`, `fluids` or `entities`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pattern {
    Any,
    Id(String),
    Tag(String),
}

impl Pattern {
    fn parse(text: &str) -> Self {
        match text {
            "*" => Self::Any,
            _ => match text.strip_prefix('#') {
                Some(tag) => Self::Tag(full(tag)),
                None => Self::Id(full(text)),
            },
        }
    }

    fn matches(&self, registry: RegistryKey, id: &str, number: u16) -> bool {
        match self {
            Self::Any => true,
            Self::Id(want) => want == id,
            Self::Tag(tag) => get_tag_ids(registry, tag).is_some_and(|ids| ids.contains(&number)),
        }
    }
}

/// One rule file.
#[derive(Clone, Debug)]
pub struct Rule {
    /// The mod whose options `enabled_if` names.
    pub owner: String,
    blocks: Vec<Pattern>,
    fluids: Vec<Pattern>,
    entities: Vec<Pattern>,
    condition: Option<Condition>,
    /// Over the owner's config options.
    pub enabled_if: Option<Condition>,
    pub order: i32,
    lines: Vec<Value>,
}

impl Rule {
    /// A rule file of mod `owner`.
    ///
    /// # Errors
    ///
    /// Without `blocks`, `fluids` or `entities`, without `lines`, or with a
    /// condition that does not parse.
    pub fn parse(owner: &str, json: &Value) -> Result<Self, String> {
        let patterns = |key: &str| -> Vec<Pattern> {
            json.get(key)
                .and_then(Value::as_array)
                .map_or_default(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .map(Pattern::parse)
                        .collect()
                })
        };
        let (blocks, fluids, entities) =
            (patterns("blocks"), patterns("fluids"), patterns("entities"));
        let lines = json
            .get("lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if (blocks.is_empty() && fluids.is_empty() && entities.is_empty()) || lines.is_empty() {
            return Err("a look rule needs blocks, fluids or entities, and lines".to_owned());
        }
        let condition = |key: &str| -> Result<Option<Condition>, String> {
            json.get(key)
                .and_then(Value::as_str)
                .map(|text| Condition::parse(text).map_err(|e| format!("{key}: {e}")))
                .transpose()
        };
        check_element_conditions(&Value::Array(lines.clone()))?;
        Ok(Self {
            owner: owner.to_owned(),
            blocks,
            fluids,
            entities,
            condition: condition("if")?,
            enabled_if: condition("enabled_if")?,
            order: json
                .get("order")
                .and_then(Value::as_i64)
                .and_then(|o| i32::try_from(o).ok())
                .unwrap_or(100),
            lines,
        })
    }

    /// Whether the rule is about `subject` and its `if` holds.
    #[must_use]
    pub fn applies(&self, subject: Subject, sources: &Sources) -> bool {
        let about = match subject {
            Subject::Block { id, block } => self
                .blocks
                .iter()
                .any(|p| p.matches(RegistryKey::Block, id, block)),
            Subject::Fluid { id, fluid } => self
                .fluids
                .iter()
                .any(|p| p.matches(RegistryKey::Fluid, id, fluid)),
            Subject::Entity { id, ty } => self
                .entities
                .iter()
                .any(|p| p.matches(RegistryKey::EntityType, id, ty)),
        };
        about && self.condition.as_ref().is_none_or(|c| sources.holds(c))
    }

    /// Whether it names fluids.
    #[must_use]
    pub fn about_fluids(&self) -> bool {
        !self.fluids.is_empty()
    }

    /// The lines for `sources`; empty ones are left out.
    #[must_use]
    pub fn lines(&self, sources: &Sources) -> Vec<Line> {
        self.lines
            .iter()
            .map(|line| fill_line(line, sources))
            .filter(|line| !line.is_empty())
            .collect()
    }
}

/// Every element `if` in `lines` parses.
fn check_element_conditions(value: &Value) -> Result<(), String> {
    match value {
        Value::Array(items) => items.iter().try_for_each(check_element_conditions),
        Value::Object(object) => {
            if let Some(text) = object.get("if").and_then(Value::as_str) {
                Condition::parse(text).map_err(|e| format!("element if: {e}"))?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `minecraft:` in front of a bare name.
fn full(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

/// The rules in `data/*/look/*.json` of an extracted mod, sorted by file.
#[must_use]
pub fn load_dir(owner: &str, extracted: &Path) -> Vec<Rule> {
    let mut files = Vec::new();
    for namespace in std::fs::read_dir(extracted.join("data"))
        .into_iter()
        .flatten()
        .flatten()
    {
        for entry in std::fs::read_dir(namespace.path().join("look"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                files.push(path);
            }
        }
    }
    files.sort();
    files
        .iter()
        .filter_map(|path| {
            let mut json = read_json(path)?;
            if let Err(e) = pumpkin_mod::live::resolve_file(path, &mut json) {
                melon_base::warn!("{}: {e}", path.display());
                return None;
            }
            Rule::parse(owner, &json)
                .inspect_err(|e| melon_base::warn!("{}: {e}", path.display()))
                .ok()
        })
        .collect()
}

/// A JSON file, or a warning.
pub(crate) fn read_json(path: &Path) -> Option<Value> {
    match std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|e| e.to_string()))
    {
        Ok(json) => Some(json),
        Err(e) => {
            melon_base::warn!("{}: {e}", path.display());
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ids_tags_and_conditions() {
        let rule = Rule::parse(
            "t",
            &json!({"blocks": ["wheat", "#minecraft:logs"], "if": "block.age", "lines": [[{"text": "x"}]]}),
        )
        .unwrap();
        let wheat = Subject::Block {
            id: "minecraft:wheat",
            block: pumpkin_data::Block::WHEAT.id.as_u16(),
        };
        let log = Subject::Block {
            id: "minecraft:oak_log",
            block: pumpkin_data::Block::OAK_LOG.id.as_u16(),
        };
        let mut sources = Sources::default();
        assert!(!rule.applies(wheat, &sources));
        sources.set("block.age", 2);
        assert!(rule.applies(wheat, &sources));
        assert!(rule.applies(log, &sources));
        assert!(!rule.applies(
            Subject::Entity {
                id: "minecraft:cow",
                ty: 0
            },
            &sources
        ));
        assert_eq!(rule.lines(&sources).len(), 1);
        assert!(Rule::parse("t", &json!({"lines": [[{"text": "x"}]]})).is_err());
        assert!(
            Rule::parse(
                "t",
                &json!({"blocks": ["*"], "if": "a ==", "lines": [[{"text": "x"}]]})
            )
            .is_err()
        );
        assert!(
            Rule::parse(
                "t",
                &json!({"blocks": ["*"], "lines": [[{"text": "x", "if": "&& b"}]]})
            )
            .is_err()
        );
    }

    #[test]
    fn fluids_match_by_id_tag_or_any() {
        let rule = |fluids: Value| {
            Rule::parse(
                "t",
                &json!({"fluids": fluids, "if": "fluid.level >= 8 && fluid.source", "lines": [[{"text": "x"}]]}),
            )
            .unwrap()
        };
        let water = Subject::Fluid {
            id: "minecraft:water",
            fluid: pumpkin_data::fluid::Fluid::WATER.id,
        };
        let lava = Subject::Fluid {
            id: "minecraft:lava",
            fluid: pumpkin_data::fluid::Fluid::LAVA.id,
        };
        let mut sources = Sources::default();
        sources.set("fluid.level", 8);
        sources.set("fluid.source", true);
        for (patterns, on_water, on_lava) in [
            (json!(["minecraft:water"]), true, false),
            (json!(["#minecraft:lava"]), false, true),
            (json!(["*"]), true, true),
        ] {
            let rule = rule(patterns);
            assert!(rule.about_fluids());
            assert_eq!(rule.applies(water, &sources), on_water);
            assert_eq!(rule.applies(lava, &sources), on_lava);
        }
        let block_rule =
            Rule::parse("t", &json!({"blocks": ["*"], "lines": [[{"text": "x"}]]})).unwrap();
        assert!(!block_rule.about_fluids() && !block_rule.applies(water, &sources));
        sources.set("fluid.source", false);
        assert!(!rule(json!(["*"])).applies(water, &sources));
    }
}
