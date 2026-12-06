//! Crafting layouts of vanilla's menus: which slots are a menu's input
//! grid, result and inventory, embedded as JSON.

use serde::Deserialize;
use std::sync::LazyLock;

/// One menu's crafting slots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CraftingLayout {
    /// `minecraft:<id>` of the embedded entry.
    pub id: String,
    /// The menu type (`MenuType` name, `minecraft:inventory` for the
    /// player's own).
    pub menu: String,
    /// The input slots, row by row.
    pub inputs: Vec<usize>,
    /// The grid's width and height; `None` for loose inputs.
    pub grid: Option<(usize, usize)>,
    pub result: Option<usize>,
    /// The first inventory slot and the inventory's slot count.
    pub inventory: (usize, usize),
    /// The recipe types this menu makes (`minecraft:crafting`...).
    pub recipe_types: Vec<String>,
    /// The recipe book shown beside it.
    pub book: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    menu: String,
    #[serde(default)]
    grid: Option<RawGrid>,
    #[serde(default)]
    inputs: Option<Vec<usize>>,
    #[serde(default)]
    result: Option<usize>,
    inventory: RawInventory,
    #[serde(default)]
    recipe_types: Vec<String>,
    #[serde(default)]
    book: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGrid {
    width: usize,
    height: usize,
    first_slot: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawInventory {
    first_slot: usize,
    #[serde(default = "player_slots")]
    count: usize,
}

const fn player_slots() -> usize {
    36
}

impl CraftingLayout {
    /// Parses one entry; `grid` and `inputs` exclude each other.
    fn parse(id: &str, json: serde_json::Value) -> Result<Self, String> {
        let raw: Raw = serde_json::from_value(json).map_err(|e| e.to_string())?;
        let (inputs, grid) = match (raw.grid, raw.inputs) {
            (Some(g), None) => (
                (g.first_slot..g.first_slot + g.width * g.height).collect(),
                Some((g.width, g.height)),
            ),
            (None, Some(inputs)) => (inputs, None),
            (Some(_), Some(_)) => return Err("give grid or inputs, not both".to_owned()),
            (None, None) => return Err("a layout needs grid or inputs".to_owned()),
        };
        let menu = qualify(&raw.menu);
        Ok(Self {
            id: id.to_owned(),
            menu,
            inputs,
            grid,
            result: raw.result,
            inventory: (raw.inventory.first_slot, raw.inventory.count),
            recipe_types: raw.recipe_types.iter().map(|t| qualify(t)).collect(),
            book: raw.book.as_deref().map(qualify),
        })
    }

    /// Whether recipes of `recipe_type` are made here.
    #[must_use]
    pub fn makes(&self, recipe_type: &str) -> bool {
        self.recipe_types.iter().any(|t| t == recipe_type)
    }

    /// The menu slot of input `index`, counted as the grid's cells.
    #[must_use]
    pub fn input_slot(&self, index: usize) -> Option<usize> {
        self.inputs.get(index).copied()
    }

    /// The inventory's menu slots.
    #[must_use]
    pub fn inventory_slots(&self) -> std::ops::Range<usize> {
        self.inventory.0..self.inventory.0 + self.inventory.1
    }
}

fn qualify(name: &str) -> String {
    if name.contains(':') {
        name.to_owned()
    } else {
        format!("minecraft:{name}")
    }
}

/// Vanilla's crafting menus.
const VANILLA: &str = r#"[
  {"id": "inventory", "menu": "inventory", "grid": {"width": 2, "height": 2, "first_slot": 1}, "result": 0,
   "inventory": {"first_slot": 9}, "recipe_types": ["crafting"], "book": "crafting"},
  {"id": "crafting", "menu": "crafting", "grid": {"width": 3, "height": 3, "first_slot": 1}, "result": 0,
   "inventory": {"first_slot": 10}, "recipe_types": ["crafting"], "book": "crafting"},
  {"id": "furnace", "menu": "furnace", "grid": {"width": 1, "height": 1, "first_slot": 0}, "result": 2,
   "inventory": {"first_slot": 3}, "recipe_types": ["smelting"], "book": "furnace"},
  {"id": "blast_furnace", "menu": "blast_furnace", "grid": {"width": 1, "height": 1, "first_slot": 0}, "result": 2,
   "inventory": {"first_slot": 3}, "recipe_types": ["blasting"], "book": "blast_furnace"},
  {"id": "smoker", "menu": "smoker", "grid": {"width": 1, "height": 1, "first_slot": 0}, "result": 2,
   "inventory": {"first_slot": 3}, "recipe_types": ["smoking"], "book": "smoker"},
  {"id": "crafter", "menu": "crafter_3x3", "grid": {"width": 3, "height": 3, "first_slot": 0},
   "inventory": {"first_slot": 9}, "recipe_types": ["crafting"]},
  {"id": "stonecutter", "menu": "stonecutter", "inputs": [0], "result": 1,
   "inventory": {"first_slot": 2}, "recipe_types": ["stonecutting"]},
  {"id": "smithing", "menu": "smithing", "inputs": [0, 1, 2], "result": 3,
   "inventory": {"first_slot": 4}, "recipe_types": ["smithing"]},
  {"id": "brewing_stand", "menu": "brewing_stand", "inputs": [3, 0, 1, 2],
   "inventory": {"first_slot": 5}, "recipe_types": ["brewing"]},
  {"id": "anvil", "menu": "anvil", "inputs": [0, 1], "result": 2,
   "inventory": {"first_slot": 3}, "recipe_types": ["anvil"]}
]"#;

static VANILLA_LAYOUTS: LazyLock<Vec<CraftingLayout>> = LazyLock::new(|| {
    let list: Vec<serde_json::Value> =
        serde_json::from_str(VANILLA).expect("the embedded layouts are valid JSON");
    list.into_iter()
        .map(|mut json| {
            let id = json
                .as_object_mut()
                .and_then(|o| o.remove("id"))
                .and_then(|v| v.as_str().map(str::to_owned))
                .expect("each embedded layout has an id");
            CraftingLayout::parse(&format!("minecraft:{id}"), json)
                .expect("the embedded layouts parse")
        })
        .collect()
});

/// The embedded layout of vanilla's `menu` (`minecraft:crafting`...).
#[must_use]
pub fn vanilla(menu: &str) -> Option<&'static CraftingLayout> {
    VANILLA_LAYOUTS.iter().find(|l| l.menu == menu)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn vanilla_layouts_match_the_menus() {
        let crafting = vanilla("minecraft:crafting").unwrap();
        assert_eq!(crafting.inputs, (1..10).collect::<Vec<_>>());
        assert_eq!(crafting.grid, Some((3, 3)));
        assert_eq!(crafting.result, Some(0));
        assert_eq!(crafting.inventory_slots(), 10..46);
        assert!(crafting.makes("minecraft:crafting"));
        let brewing = vanilla("minecraft:brewing_stand").unwrap();
        assert_eq!(brewing.input_slot(0), Some(3));
        assert_eq!(brewing.result, None);
        assert_eq!(vanilla("minecraft:inventory").unwrap().grid, Some((2, 2)));
    }

    #[test]
    fn parse_errors_and_qualified_names() {
        let ok = CraftingLayout::parse(
            "m:press",
            json!({"menu": "generic_9x3", "inputs": [0, 1], "result": 2,
                   "inventory": {"first_slot": 27}, "recipe_types": ["m:pressing"]}),
        )
        .unwrap();
        assert_eq!(ok.menu, "minecraft:generic_9x3");
        assert_eq!(ok.recipe_types, ["m:pressing"]);
        assert_eq!(ok.inventory, (27, 36));
        let both = json!({"menu": "crafting", "inputs": [0], "grid": {"width": 1, "height": 1, "first_slot": 0},
                          "inventory": {"first_slot": 1}});
        assert!(CraftingLayout::parse("m:x", both).is_err());
        let none = json!({"menu": "crafting", "inventory": {"first_slot": 1}});
        assert!(CraftingLayout::parse("m:x", none).is_err());
        let unknown =
            json!({"menu": "crafting", "inputs": [0], "inventory": {"first_slot": 1}, "slots": 3});
        assert!(CraftingLayout::parse("m:x", unknown).is_err());
    }
}
