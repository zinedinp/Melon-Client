//! What rules can read about the target: its name, mod, block state, health
//! and how it is mined.

use crate::entity::tracker::ClientEntity;
use melon_protocol::component::Component;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, get_tag_ids};
use pumpkin_data::{Block, BlockStateId};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The tools that mine blocks, by `minecraft:mineable/<tool>` tag.
const TOOLS: [&str; 4] = ["pickaxe", "axe", "shovel", "hoe"];
/// The tool tiers a block may need, best first, with the item prefix.
const TIERS: [(&str, &str); 3] = [
    ("minecraft:needs_diamond_tool", "diamond"),
    ("minecraft:needs_iron_tool", "iron"),
    ("minecraft:needs_stone_tool", "stone"),
];

/// A source's value.
#[derive(Clone, Debug, PartialEq)]
pub enum SourceValue {
    Json(Value),
    /// A text that already is a component (an entity's custom name).
    Component(Component),
}

impl SourceValue {
    /// True, a number other than 0, or a text that is not empty.
    #[must_use]
    pub fn truthy(&self) -> bool {
        match self {
            Self::Json(Value::Bool(b)) => *b,
            Self::Json(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
            Self::Json(Value::String(s)) => !s.is_empty(),
            Self::Json(_) => false,
            Self::Component(_) => true,
        }
    }

    /// The value as a number, when it is one.
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Json(value) => value.as_f64().or_else(|| value.as_str()?.parse().ok()),
            Self::Component(_) => None,
        }
    }
}

/// Mod names by namespace, for `target.mod`.
#[derive(Clone, Debug, Default)]
pub struct ModNames(BTreeMap<String, String>);

impl ModNames {
    pub fn insert(&mut self, namespace: &str, name: &str) {
        self.0.insert(namespace.to_owned(), name.to_owned());
    }

    /// The name of the mod behind `namespace`; `Minecraft` for vanilla.
    #[must_use]
    pub fn name(&self, namespace: &str) -> String {
        match self.0.get(namespace) {
            Some(name) => name.clone(),
            None if namespace == "minecraft" => "Minecraft".to_owned(),
            None => namespace.to_owned(),
        }
    }
}

/// The sources of one target, by name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources(BTreeMap<String, SourceValue>);

impl Sources {
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&SourceValue> {
        self.0.get(key)
    }

    /// `if`: `name` true, or `!name` false or missing.
    #[must_use]
    pub fn check(&self, condition: &str) -> bool {
        match condition.strip_prefix('!') {
            Some(name) => !self.get(name).is_some_and(SourceValue::truthy),
            None => self.get(condition).is_some_and(SourceValue::truthy),
        }
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0
            .insert(key.to_owned(), SourceValue::Json(value.into()));
    }

    pub fn set_component(&mut self, key: &str, value: Component) {
        self.0.insert(key.to_owned(), SourceValue::Component(value));
    }

    /// A block state, mined with `held`.
    #[must_use]
    pub fn for_block(state: u16, held: &ItemStack, mods: &ModNames) -> Self {
        let mut sources = Self::default();
        let Some(state_id) = BlockStateId::new(state) else {
            return sources;
        };
        let block = Block::from_state_id(state_id);
        let id = full_id(block.name);
        let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", block.name));
        sources.set(
            "target.name",
            json!({ "translate": format!("block.{namespace}.{path}") }),
        );
        sources.set("target.mod", mods.name(namespace));
        if Item::from_registry_key(&id).is_some() {
            sources.set("target.item", id.clone());
        }
        sources.set("target.id", id.clone());
        sources.block_properties(block, state_id);
        sources.harvest(block, state_id, held);
        sources
    }

    /// `block.<name>` and, for numbers, `block.<name>.max` over the block's states.
    fn block_properties(&mut self, block: &'static Block, state_id: BlockStateId) {
        let Some(props) = block.properties(state_id) else {
            return;
        };
        for prop in props.to_props() {
            let (key, value) = (prop.key_str(), prop.value_str());
            match value.parse::<i64>() {
                Ok(number) => {
                    self.set(&format!("block.{key}"), number);
                    if let Some(max) = property_max(block, key) {
                        self.set(&format!("block.{key}.max"), max);
                    }
                }
                Err(_) => match value {
                    "true" | "false" => self.set(&format!("block.{key}"), value == "true"),
                    _ => self.set(&format!("block.{key}"), value),
                },
            }
        }
    }

    /// `harvest.*`: the tool for the block and whether `held` gets the drops.
    fn harvest(&mut self, block: &'static Block, state_id: BlockStateId, held: &ItemStack) {
        let needed = state_id.to_state().tool_required();
        self.set("harvest.needed", needed);
        self.set("harvest.ok", !needed || held.is_correct_for_drops(block));
        let tagged = |tag: &str| {
            get_tag_ids(RegistryKey::Block, tag).is_some_and(|ids| ids.contains(&block.id.as_u16()))
        };
        let Some(tool) = TOOLS
            .iter()
            .find(|tool| tagged(&format!("minecraft:mineable/{tool}")))
        else {
            return;
        };
        let tier = TIERS
            .iter()
            .find(|(tag, _)| tagged(tag))
            .map_or("wooden", |&(_, tier)| tier);
        if needed || tier != "wooden" {
            self.set("harvest.tool", format!("minecraft:{tier}_{tool}"));
        }
    }

    /// A tracked entity; `name` replaces the type's name (players).
    #[must_use]
    pub fn for_entity(entity: &ClientEntity, name: Option<Component>, mods: &ModNames) -> Self {
        let mut sources = Self::default();
        let id = full_id(entity.ty.resource_name);
        let (namespace, path) = id
            .split_once(':')
            .unwrap_or(("minecraft", entity.ty.resource_name));
        match name.or_else(|| entity.custom_name.as_deref().cloned()) {
            Some(name) => sources.set_component("target.name", name),
            None => sources.set(
                "target.name",
                json!({ "translate": format!("entity.{namespace}.{path}") }),
            ),
        }
        sources.set("target.mod", mods.name(namespace));
        let egg = format!("{id}_spawn_egg");
        if Item::from_registry_key(&egg).is_some() {
            sources.set("target.item", egg);
        }
        sources.set("target.id", id);
        if let Some(max) = default_max_health(entity) {
            sources.set("entity.health", f64::from(entity.appearance.health));
            sources.set("entity.max_health", max);
        }
        sources
    }
}

/// `minecraft:` in front of a vanilla name; mod blocks carry their namespace.
fn full_id(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

/// The highest number `key` takes over the states of `block`.
fn property_max(block: &'static Block, key: &str) -> Option<i64> {
    block
        .states
        .iter()
        .map(|state| state.id)
        .filter_map(|id| block.properties(id))
        .filter_map(|props| {
            props
                .to_props()
                .into_iter()
                .find(|prop| prop.key_str() == key)
                .and_then(|prop| prop.value_str().parse::<i64>().ok())
        })
        .max()
}

/// The type's `max_health` attribute; none for entities without health.
fn default_max_health(entity: &ClientEntity) -> Option<f64> {
    entity
        .ty
        .attributes
        .iter()
        .find(|(attribute, _)| *attribute == pumpkin_data::attributes::Attributes::MAX_HEALTH)
        .map(|&(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheat_has_age_and_its_max() {
        let wheat = Block::WHEAT.default_state.id.as_u16();
        let sources = Sources::for_block(wheat, ItemStack::EMPTY, &ModNames::default());
        assert_eq!(
            sources.get("target.id"),
            Some(&SourceValue::Json(json!("minecraft:wheat")))
        );
        assert_eq!(sources.get("block.age"), Some(&SourceValue::Json(json!(0))));
        assert_eq!(
            sources.get("block.age.max"),
            Some(&SourceValue::Json(json!(7)))
        );
        assert_eq!(
            sources.get("target.mod"),
            Some(&SourceValue::Json(json!("Minecraft")))
        );
        assert!(sources.check("!block.age"));
        assert!(sources.check("harvest.ok"));
    }

    #[test]
    fn iron_ore_needs_a_stone_pickaxe() {
        let ore = Block::IRON_ORE.default_state.id.as_u16();
        let sources = Sources::for_block(ore, ItemStack::EMPTY, &ModNames::default());
        assert_eq!(
            sources.get("harvest.tool"),
            Some(&SourceValue::Json(json!("minecraft:stone_pickaxe")))
        );
        assert!(sources.check("harvest.needed"));
        assert!(sources.check("!harvest.ok"));
    }
}
