//! `data/<ns>/look/*.json`: which lines show for which blocks and entities.

use super::element::Line;
use super::sources::Sources;
use super::template::fill_line;
use pumpkin_data::tag::{RegistryKey, get_tag_ids};
use serde_json::Value;
use std::path::Path;

/// What a rule looks at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject<'a> {
    Block { id: &'a str, block: u16 },
    Entity { id: &'a str, ty: u16 },
}

/// One entry of `blocks` or `entities`.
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
    entities: Vec<Pattern>,
    condition: Option<String>,
    pub enabled_if: Option<String>,
    pub order: i32,
    lines: Vec<Value>,
}

impl Rule {
    /// A rule file of mod `owner`; `None` without `blocks`/`entities` or `lines`.
    #[must_use]
    pub fn parse(owner: &str, json: &Value) -> Option<Self> {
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
        let (blocks, entities) = (patterns("blocks"), patterns("entities"));
        let lines = json.get("lines")?.as_array()?.clone();
        if (blocks.is_empty() && entities.is_empty()) || lines.is_empty() {
            return None;
        }
        Some(Self {
            owner: owner.to_owned(),
            blocks,
            entities,
            condition: json.get("if").and_then(Value::as_str).map(str::to_owned),
            enabled_if: json
                .get("enabled_if")
                .and_then(Value::as_str)
                .map(str::to_owned),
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
            Subject::Entity { id, ty } => self
                .entities
                .iter()
                .any(|p| p.matches(RegistryKey::EntityType, id, ty)),
        };
        about && self.condition.as_deref().is_none_or(|c| sources.check(c))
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
            let rule = Rule::parse(owner, &json);
            if rule.is_none() {
                melon_base::warn!(
                    "{}: a look rule needs blocks or entities, and lines",
                    path.display()
                );
            }
            rule
        })
        .collect()
}

/// A JSON file, or a warning.
pub(super) fn read_json(path: &Path) -> Option<Value> {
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
        assert!(Rule::parse("t", &json!({"lines": [[{"text": "x"}]]})).is_none());
    }
}
