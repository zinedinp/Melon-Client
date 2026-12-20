//! Vanilla `CreativeModeTabs`.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{LazyLock, PoisonError, RwLock};

use pumpkin_data::data_component_impl::{
    BlockStateImpl, FireworksImpl, InstrumentImpl, OminousBottleAmplifierImpl, PaintingVariantImpl,
    PotionContentsImpl, StoredEnchantmentsImpl,
};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use serde::Deserialize;

/// `CreativeModeTab.Type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabType {
    #[default]
    Category,
    Hotbar,
    Search,
    Inventory,
}

/// `CreativeModeTab.Row`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Row {
    Top,
    Bottom,
}

#[derive(Deserialize)]
struct TabFile {
    tabs: Vec<TabEntry>,
}

#[derive(Deserialize)]
struct TabEntry {
    id: String,
    row: Row,
    column: u8,
    title: String,
    icon: String,
    #[serde(rename = "type")]
    kind: TabType,
    #[serde(flatten)]
    look: TabLook,
    background: String,
    #[serde(default)]
    operator_only: bool,
    items: Vec<ItemEntry>,
}

/// Where a tab sits and what it draws; a mod's tab may leave them out.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct TabLook {
    /// In the row's right corner, like the inventory and search tabs.
    #[serde(default)]
    pub aligned_right: bool,
    #[serde(default = "default_true")]
    pub show_title: bool,
    #[serde(default = "default_true")]
    pub scrollbar: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ItemEntry {
    Plain(String),
    Detailed {
        #[serde(default)]
        item: Option<String>,
        #[serde(default)]
        generator: Option<String>,
        #[serde(default)]
        search_only: bool,
        #[serde(default)]
        parent_only: bool,
    },
}

/// One tab, its contents built.
#[derive(Clone)]
pub struct CreativeTab {
    pub id: String,
    pub row: Row,
    pub column: u8,
    /// `itemGroup.*` translation key.
    pub title: String,
    pub icon: ItemStack,
    pub kind: TabType,
    pub look: TabLook,
    /// `textures/gui/container/creative_inventory/<background>.png`.
    pub background: String,
    /// The operator utilities tab, hidden unless enabled and permitted.
    pub operator_only: bool,
    /// `getDisplayItems`: what the tab itself shows.
    pub items: Vec<ItemStack>,
    /// Where in [`Self::items`] those only operators see begin.
    pub operator_from: usize,
    /// `getSearchTabDisplayItems`: what it adds to the search tab.
    pub search_items: Vec<ItemStack>,
}

impl CreativeTab {
    /// `getDisplayItems`, built with `hasPermissions` or without.
    #[must_use]
    pub fn shown_items(&self, operator: bool) -> &[ItemStack] {
        if operator {
            &self.items
        } else {
            &self.items[..self.operator_from]
        }
    }

    /// `CreativeModeTab.contains`: for the tooltip's list of tabs.
    #[must_use]
    pub fn contains(&self, stack: &ItemStack) -> bool {
        self.items.iter().any(|s| s.item.id == stack.item.id)
    }
}

/// Vanilla tabs only. Prefer [`tabs`] once zip-mods may have appended theirs.
pub static TABS: LazyLock<Vec<CreativeTab>> = LazyLock::new(load);

/// Vanilla's and the mods' tabs once a mod added some. Each set is leaked:
/// [`tabs`] hands out `'static` slices, and sets change only on a mod reload.
static WITH_MODS: RwLock<Option<&'static [CreativeTab]>> = RwLock::new(None);

/// Vanilla tabs, then tabs from enabled zip-mods (`data/*/creative_tab.json`).
pub fn tabs() -> &'static [CreativeTab] {
    let with_mods = *WITH_MODS.read().unwrap_or_else(PoisonError::into_inner);
    with_mods.unwrap_or_else(|| TABS.as_slice())
}

/// Reads `data/<ns>/creative_tab.json` from extracted zip-mods and appends their tabs.
pub(crate) fn apply_extracted_mods(extracted: impl IntoIterator<Item = impl AsRef<Path>>) {
    let extra: Vec<CreativeTab> = extracted
        .into_iter()
        .flat_map(|dir| collect_mod_tabs(dir.as_ref()))
        .collect();
    if extra.is_empty() {
        *WITH_MODS.write().unwrap_or_else(PoisonError::into_inner) = None;
        return;
    }
    let mut tabs = load();
    let existing: std::collections::HashSet<String> = tabs.iter().map(|t| t.id.clone()).collect();
    tabs.extend(extra.into_iter().filter(|tab| !existing.contains(&tab.id)));
    fill_search(&mut tabs);
    publish(tabs);
}

/// Scan instance `mods/.cache` and apply enabled mods' creative tabs.
pub fn apply_from_game_dir(game_dir: &Path) {
    let extracted = pumpkin_mod::extracted_mods(&game_dir.join("mods").join(".cache"));
    pumpkin_mod::live::load_all(game_dir, &extracted);
    pumpkin_mod::register_data(&extracted);
    super::recipes::layers::install(super::recipes::layers::load_extracted(&extracted));
    super::look::install(&extracted);
    apply_extracted_mods(extracted);
}

fn publish(tabs: Vec<CreativeTab>) {
    *WITH_MODS.write().unwrap_or_else(PoisonError::into_inner) = Some(tabs.leak());
}

fn load() -> Vec<CreativeTab> {
    let file: TabFile =
        serde_json::from_str(include_str!("creative_tabs.json")).expect("creative_tabs.json");
    let mut tabs: Vec<CreativeTab> = file.tabs.into_iter().map(tab_from_entry).collect();
    fill_search(&mut tabs);
    tabs
}

fn tab_from_entry(entry: TabEntry) -> CreativeTab {
    let mut items = Vec::new();
    let mut search_items = Vec::new();
    for item in entry.items {
        let (stacks, search_only, parent_only) = match item {
            ItemEntry::Plain(name) => (stack(&name).into_iter().collect(), false, false),
            ItemEntry::Detailed {
                item,
                generator,
                search_only,
                parent_only,
            } => {
                let stacks = match generator.as_deref() {
                    Some(generator) => generate(generator, item.as_deref()),
                    None => item.as_deref().and_then(stack).into_iter().collect(),
                };
                (stacks, search_only, parent_only)
            }
        };
        if !search_only {
            items.extend(stacks.iter().cloned());
        }
        if !parent_only {
            search_items.extend(stacks);
        }
    }
    CreativeTab {
        icon: stack(&entry.icon).unwrap_or_else(crate::inventory::empty),
        id: entry.id,
        row: entry.row,
        column: entry.column,
        title: entry.title,
        kind: entry.kind,
        look: entry.look,
        background: entry.background,
        operator_only: entry.operator_only,
        operator_from: if entry.operator_only { 0 } else { items.len() },
        items,
        search_items,
    }
}

fn fill_search(tabs: &mut [CreativeTab]) {
    let mut all: Vec<ItemStack> = Vec::new();
    // Stacks so far by item: only those can be equal.
    let mut by_item: rustc_hash::FxHashMap<u16, Vec<usize>> = rustc_hash::FxHashMap::default();
    let mut operator_from = 0;
    let (operators, others): (Vec<_>, Vec<_>) = tabs
        .iter()
        .filter(|t| t.kind != TabType::Search)
        .partition(|t| t.operator_only);
    for tab in others.into_iter().chain(operators) {
        for stack in &tab.search_items {
            let same = by_item.entry(stack.item.id).or_default();
            if !same
                .iter()
                .any(|&i| all[i].are_items_and_components_equal(stack))
            {
                same.push(all.len());
                all.push(stack.clone());
            }
        }
        if !tab.operator_only {
            operator_from = all.len();
        }
    }
    if let Some(search) = tabs.iter_mut().find(|t| t.kind == TabType::Search) {
        search.items = all;
        search.operator_from = operator_from;
    }
}

#[derive(Deserialize)]
struct ModTabFile {
    id: String,
    title: String,
    icon: String,
    row: Row,
    column: u8,
    #[serde(flatten)]
    look: TabLook,
    #[serde(default = "default_background")]
    background: String,
    #[serde(rename = "type", default)]
    kind: TabType,
    #[serde(default)]
    operator_only: bool,
    #[serde(default)]
    items: Vec<ItemEntry>,
}

const fn default_true() -> bool {
    true
}

fn default_background() -> String {
    "tab_items".to_owned()
}

fn collect_mod_tabs(extracted: &Path) -> Vec<CreativeTab> {
    let data = extracted.join("data");
    let Ok(namespaces) = std::fs::read_dir(&data) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = namespaces
        .filter_map(Result::ok)
        .map(|e| e.path().join("creative_tab.json"))
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(&path).ok()?;
            let mut json = serde_json::from_str::<serde_json::Value>(&text).ok()?;
            if let Err(e) = pumpkin_mod::live::resolve_file(&path, &mut json) {
                melon_base::warn!("{}: {e}", path.display());
                return None;
            }
            serde_json::from_value::<ModTabFile>(json)
                .ok()
                .map(tab_from_mod)
        })
        .collect()
}

fn tab_from_mod(entry: ModTabFile) -> CreativeTab {
    tab_from_entry(TabEntry {
        id: entry.id,
        row: entry.row,
        column: entry.column,
        title: entry.title,
        icon: entry.icon,
        kind: entry.kind,
        look: entry.look,
        background: entry.background,
        operator_only: entry.operator_only,
        items: entry.items,
    })
}

fn stack(name: &str) -> Option<ItemStack> {
    Some(ItemStack::new(1, intern_item(name)?))
}

/// [`Item::from_registry_key`]: vanilla's items and those the mods registered
/// (`pumpkin_mod::register_data`). An unknown name is logged and `None`: an
/// item the server doesn't know is never made up.
pub fn intern_item(name: &str) -> Option<&'static Item> {
    if name.is_empty() {
        return None;
    }
    let item = Item::from_registry_key(name);
    if item.is_none() {
        melon_base::warn!("Unknown item {name}");
    }
    item
}

/// `stack(name)` changed by `f`.
fn stack_with(name: &str, f: &dyn Fn(&mut ItemStack)) -> Option<ItemStack> {
    stack(name).map(|mut s| {
        f(&mut s);
        s
    })
}

/// Every potion as `item` (a potion, splash, lingering or tipped arrow).
fn potions(item: &str) -> Vec<ItemStack> {
    let Some(item) = intern_item(item) else {
        return Vec::new();
    };
    (0..=u8::MAX)
        .filter_map(pumpkin_data::potion::Potion::from_id)
        .map(|potion| potion_stack(item, potion))
        .collect()
}

/// `PotionContents.createItemStack`: `item` holding `potion`.
#[must_use]
pub fn potion_stack(item: &'static Item, potion: &pumpkin_data::potion::Potion) -> ItemStack {
    let mut stack = ItemStack::new(1, item);
    stack.set_data_component(PotionContentsImpl {
        potion_id: Some(i32::from(potion.id)),
        custom_color: None,
        custom_effects: Vec::new(),
        custom_name: None,
    });
    stack
}

/// Every enchantment's book, at each level when `all_levels`, else at its highest.
fn enchanted_books(all_levels: bool) -> Vec<ItemStack> {
    let mut enchantments: Vec<_> = pumpkin_data::Enchantment::all().copied().collect();
    enchantments.sort_by_key(|e| e.registry_key);
    enchantments
        .into_iter()
        .flat_map(|enchantment| {
            let levels = if all_levels {
                1..=enchantment.max_level
            } else {
                enchantment.max_level..=enchantment.max_level
            };
            levels.filter_map(move |level| {
                stack("enchanted_book").map(|mut s| {
                    s.set_data_component(StoredEnchantmentsImpl {
                        enchantment: Cow::Owned(vec![(enchantment, level)]),
                    });
                    s
                })
            })
        })
        .collect()
}

/// `generatePresetPaintings`: the `placeable` paintings or the others, the smallest first.
fn paintings(placeable: bool) -> Vec<ItemStack> {
    use pumpkin_data::painting_variant::PaintingVariant;
    let mut paintings: Vec<_> = PaintingVariant::all()
        .iter()
        .copied()
        .filter(|p| PaintingVariant::all_placeable().contains(p) == placeable)
        .collect();
    paintings.sort_by_key(|p| (p.width() * p.height(), p.width()));
    paintings
        .into_iter()
        .filter_map(|painting| {
            stack_with("painting", &|s| {
                s.set_data_component(PaintingVariantImpl {
                    value: Cow::Owned(format!("minecraft:{}", painting.to_name())),
                });
            })
        })
        .collect()
}

/// The stacks of one of `CreativeModeTabs`' generator functions.
fn generate(generator: &str, item: Option<&str>) -> Vec<ItemStack> {
    match generator {
        "potions" => item.map_or_else(Vec::new, potions),
        "enchanted_books_max" | "enchanted_books_all" => {
            enchanted_books(generator == "enchanted_books_all")
        }
        "goat_horns" => [
            "ponder_goat_horn",
            "sing_goat_horn",
            "seek_goat_horn",
            "feel_goat_horn",
            "admire_goat_horn",
            "call_goat_horn",
            "yearn_goat_horn",
            "dream_goat_horn",
        ]
        .iter()
        .filter_map(|instrument| {
            stack_with("goat_horn", &|s| {
                s.set_data_component(InstrumentImpl {
                    instrument: Cow::Owned(format!("minecraft:{instrument}")),
                });
            })
        })
        .collect(),
        "fireworks" => (1..=3)
            .filter_map(|duration| {
                stack_with("firework_rocket", &|s| {
                    s.set_data_component(FireworksImpl::new(duration, Vec::new()));
                })
            })
            .collect(),
        "ominous_bottles" => (0..=4)
            .filter_map(|amplifier| {
                stack_with("ominous_bottle", &|s| {
                    s.set_data_component(OminousBottleAmplifierImpl { amplifier });
                })
            })
            .collect(),
        "paintings" => paintings(true),
        "operator_paintings" => paintings(false),
        "light_blocks" => (0..=15)
            .rev()
            .filter_map(|level: u8| {
                stack_with("light", &|s| {
                    s.set_data_component(BlockStateImpl {
                        properties: Cow::Owned(vec![(
                            Cow::Borrowed("level"),
                            Cow::Owned(level.to_string()),
                        )]),
                    });
                })
            })
            .collect(),
        "test_blocks" => ["start", "log", "fail", "accept"]
            .iter()
            .filter_map(|mode| {
                stack_with("test_block", &|s| {
                    s.set_data_component(BlockStateImpl {
                        properties: Cow::Owned(vec![(Cow::Borrowed("mode"), Cow::Borrowed(*mode))]),
                    });
                })
            })
            .collect(),
        "suspicious_stews" => stack("suspicious_stew").into_iter().collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_load_with_their_items() {
        let tabs = &*TABS;
        assert_eq!(tabs.len(), 14);
        assert!(tabs.iter().all(|t| t.id != "industrial"));
        let building = &tabs[0];
        assert_eq!(building.title, "itemGroup.buildingBlocks");
        assert_eq!(building.items[0].item.registry_key, "oak_log");
        let food = tabs.iter().find(|t| t.id == "food_and_drinks").unwrap();
        assert!(
            food.items
                .iter()
                .filter(|s| s.item.registry_key == "potion")
                .count()
                > 30
        );
        let search = tabs.iter().find(|t| t.kind == TabType::Search).unwrap();
        assert!(search.items.len() > 1500);
        let ingredients = tabs.iter().find(|t| t.id == "ingredients").unwrap();
        let books = |items: &[ItemStack]| {
            items
                .iter()
                .filter(|s| s.item.registry_key == "enchanted_book")
                .count()
        };
        assert!(books(&ingredients.search_items) > books(&ingredients.items));
        let has_jigsaw = |operator| {
            let mut items = search.shown_items(operator).iter();
            items.any(|s| s.item.registry_key == "jigsaw")
        };
        assert!(has_jigsaw(true) && !has_jigsaw(false));
    }

    /// A zip-mod's `data/<ns>/creative_tab.json` orders a tab, and Melon
    /// makes it from what the file says. What the mod's blocks are like is
    /// the mod's business (`pumpkin-melon-mod-example` tests its own).
    #[test]
    fn a_mods_creative_tab_json_makes_a_tab() {
        let dir = std::env::temp_dir().join(format!(
            "melon-mod-tab-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let ns = dir.join("data/example");
        std::fs::create_dir_all(ns.join("blocks")).unwrap();
        std::fs::write(
            ns.join("blocks/thing.json"),
            r#"{"id":"example:thing","name":"Thing","hardness":1.0,"blast_resistance":1.0}"#,
        )
        .unwrap();
        pumpkin_mod::registry::load_extracted_dir(&dir);
        std::fs::write(
            ns.join("creative_tab.json"),
            r#"{
              "id": "example_things",
              "title": "itemGroup.example_things",
              "icon": "example:thing",
              "row": "bottom",
              "column": 5,
              "aligned_right": true,
              "items": ["example:thing", "minecraft:stone"]
            }"#,
        )
        .unwrap();
        let tabs = collect_mod_tabs(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(tabs.len(), 1);
        let tab = &tabs[0];
        assert_eq!(tab.id, "example_things");
        assert_eq!(tab.title, "itemGroup.example_things");
        assert_eq!(
            (tab.row, tab.column, tab.look.aligned_right),
            (Row::Bottom, 5, true)
        );
        assert_eq!(tab.kind, TabType::Category);
        assert!(tab.look.show_title && tab.look.scrollbar);
        assert_eq!(tab.icon.item.registry_key, "example:thing");
        let items: Vec<_> = tab.items.iter().map(|s| s.item.registry_key).collect();
        assert_eq!(items, ["example:thing", "stone"]);
    }

    #[test]
    fn a_mod_without_creative_tab_json_adds_no_tab() {
        let dir = std::env::temp_dir().join(format!("melon-mod-notab-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("data/example")).unwrap();
        let tabs = collect_mod_tabs(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(tabs.is_empty());
    }
}
