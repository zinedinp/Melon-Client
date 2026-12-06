//! `ClientRecipeBook`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use pumpkin_data::item_stack::ItemStack;

use super::display::{ItemSet, RecipeDisplay};
use super::layers::Layer;
use super::tabs::{BOOK_TYPES, BookType, Category, Tab};

/// Whether a book is open and whether it lists only what can be crafted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TypeSettings {
    pub open: bool,
    pub filtering: bool,
}

/// `RecipeBookSettings`, by book.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BookSettings(Vec<TypeSettings>);

impl BookSettings {
    /// The settings packet's, in `RecipeBookType` order.
    #[must_use]
    pub fn from_wire(settings: &[TypeSettings]) -> Self {
        let mut out = Self::default();
        for (wire, s) in settings.iter().enumerate() {
            if let Some(book) = u8::try_from(wire).ok().and_then(BookType::from_wire) {
                out.set(book, *s);
            }
        }
        out
    }

    #[must_use]
    pub fn get(&self, book: BookType) -> TypeSettings {
        self.0.get(book.index()).copied().unwrap_or_default()
    }

    pub fn set(&mut self, book: BookType, settings: TypeSettings) {
        if self.0.len() <= book.index() {
            self.0.resize(book.index() + 1, TypeSettings::default());
        }
        self.0[book.index()] = settings;
    }
}

/// `RecipeDisplayId`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RecipeId(pub i32);

impl RecipeId {
    #[must_use]
    pub fn is_local(self) -> bool {
        self.0 < 0
    }
}

/// `RecipeDisplayEntry`.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: RecipeId,
    pub display: RecipeDisplay,
    /// Recipes of one group in one category share a button.
    pub group: Option<i32>,
    pub category: Category,
    /// What the recipe takes, one set per slot; `None` when it can't be told.
    pub requirements: Option<Vec<ItemSet>>,
}

/// What the inventory holds, by item, for [`Stock::can_craft`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stock(HashMap<u16, u32>);

/// `Inventory.isUsableForCrafting`: not damaged, enchanted or renamed.
#[must_use]
pub fn usable_for_crafting(stack: &ItemStack) -> bool {
    use pumpkin_data::data_component_impl::{CustomNameImpl, EnchantmentsImpl};
    stack.get_damage() <= 0
        && stack
            .get_data_component::<EnchantmentsImpl>()
            .is_none_or(|e| e.enchantment.is_empty())
        && stack.get_data_component::<CustomNameImpl>().is_none()
}

impl Stock {
    /// `StackedItemContents.accountSimpleStack` over `stacks`.
    pub fn from_stacks<'a>(stacks: impl IntoIterator<Item = &'a ItemStack>) -> Self {
        let mut counts = HashMap::new();
        for stack in stacks
            .into_iter()
            .filter(|s| !s.is_empty() && usable_for_crafting(s))
        {
            *counts.entry(stack.item.id).or_insert(0) += u32::from(stack.item_count);
        }
        Self(counts)
    }

    /// Whether every set in `requirements` can be given a distinct item.
    pub fn can_craft(&self, requirements: &[ItemSet]) -> bool {
        let options: Vec<Vec<u16>> = requirements
            .iter()
            .map(|set| {
                set.items()
                    .iter()
                    .map(|i| i.id)
                    .filter(|id| self.0.contains_key(id))
                    .collect()
            })
            .collect();
        if options.iter().any(Vec::is_empty) {
            return false;
        }
        let mut assigned = vec![None; options.len()];
        let mut load: HashMap<u16, usize> = HashMap::new();
        (0..options.len()).all(|req| {
            let mut seen = HashSet::new();
            self.assign(req, &options, &mut assigned, &mut load, &mut seen)
        })
    }

    /// Kuhn's augmenting path.
    fn assign(
        &self,
        req: usize,
        options: &[Vec<u16>],
        assigned: &mut Vec<Option<u16>>,
        load: &mut HashMap<u16, usize>,
        seen: &mut HashSet<u16>,
    ) -> bool {
        for &item in &options[req] {
            if !seen.insert(item) {
                continue;
            }
            if load.get(&item).copied().unwrap_or(0) < self.0[&item] as usize {
                assigned[req] = Some(item);
                *load.entry(item).or_default() += 1;
                return true;
            }
            let holders: Vec<usize> = (0..assigned.len())
                .filter(|&other| assigned[other] == Some(item))
                .collect();
            for other in holders {
                assigned[other] = None;
                *load.entry(item).or_default() -= 1;
                if self.assign(other, options, assigned, load, seen) {
                    assigned[req] = Some(item);
                    *load.entry(item).or_default() += 1;
                    return true;
                }
                assigned[other] = Some(item);
                *load.entry(item).or_default() += 1;
            }
        }
        false
    }
}

/// `RecipeCollection`: the recipes sharing one button of the book.
#[derive(Clone, Debug)]
pub struct Collection {
    pub category: Category,
    /// The book whose search tab lists the category.
    pub search: Option<BookType>,
    pub entries: Vec<RecipeId>,
}

/// The book itself.
#[derive(Clone, Debug)]
pub struct RecipeBook {
    known: BTreeMap<RecipeId, Entry>,
    highlight: HashSet<RecipeId>,
    settings: BookSettings,
    layer: Arc<Layer>,
    /// The layer's recipes that survive, rebuilt with the collections.
    local: Vec<Entry>,
    collections: Vec<Collection>,
    revision: u64,
}

/// A revision no book had before.
fn next_revision() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Default for RecipeBook {
    fn default() -> Self {
        Self::with_layer(Arc::default())
    }
}

impl RecipeBook {
    #[must_use]
    pub fn with_layer(layer: Arc<Layer>) -> Self {
        let mut book = Self {
            known: BTreeMap::new(),
            highlight: HashSet::new(),
            settings: BookSettings::default(),
            layer,
            local: Vec::new(),
            collections: Vec::new(),
            revision: 0,
        };
        book.rebuild();
        book
    }

    pub fn add(&mut self, entry: Entry) {
        self.known.insert(entry.id, entry);
    }

    pub fn remove(&mut self, id: RecipeId) {
        self.known.remove(&id);
        self.highlight.remove(&id);
    }

    pub fn clear(&mut self) {
        self.known.clear();
        self.highlight.clear();
    }

    pub fn add_highlight(&mut self, id: RecipeId) {
        self.highlight.insert(id);
    }

    pub fn remove_highlight(&mut self, id: RecipeId) {
        self.revision = next_revision();
        self.highlight.remove(&id);
    }

    #[must_use]
    pub fn will_highlight(&self, id: RecipeId) -> bool {
        self.highlight.contains(&id)
    }

    /// Changes whenever the recipes or the settings do, for whoever caches
    /// what they show; no two books share one.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub fn settings(&self) -> &BookSettings {
        &self.settings
    }

    /// `replaceFrom`: the books the server numbers take `settings`'; a
    /// client-only book keeps its own.
    pub fn set_settings(&mut self, settings: &BookSettings) {
        self.revision = next_revision();
        for (id, info) in BOOK_TYPES.entries().into_iter().enumerate() {
            let Ok(id) = u16::try_from(id) else { break };
            if info.wire.is_some() {
                self.settings.set(BookType(id), settings.get(BookType(id)));
            }
        }
    }

    pub fn set_book(&mut self, book: BookType, open: bool, filtering: bool) {
        self.revision = next_revision();
        self.settings.set(book, TypeSettings { open, filtering });
    }

    #[must_use]
    pub fn get(&self, id: RecipeId) -> Option<&Entry> {
        self.known
            .get(&id)
            .or_else(|| self.local.iter().find(|e| e.id == id))
    }

    /// Every recipe the book shows: the server's, then the layer's.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.known.values().chain(self.local.iter())
    }

    /// Regroups after a change (`rebuildCollections`).
    pub fn rebuild(&mut self) {
        self.revision = next_revision();
        let server_results: HashSet<(Category, Vec<u16>)> =
            self.known.values().map(result_key).collect();
        self.local = self
            .layer
            .entries()
            .iter()
            .filter(|e| !self.layer.removes(&e.display))
            .filter(|e| !server_results.contains(&result_key(e)))
            .cloned()
            .collect();
        let hidden: HashSet<RecipeId> = self
            .known
            .values()
            .filter(|e| self.layer.removes(&e.display))
            .map(|e| e.id)
            .collect();
        let mut by_group: HashMap<(Category, i32), usize> = HashMap::new();
        let mut collections: Vec<Collection> = Vec::new();
        for entry in self.known.values().chain(self.local.iter()) {
            if hidden.contains(&entry.id) {
                continue;
            }
            let new = |entry: &Entry| Collection {
                category: entry.category,
                search: entry.category.book(),
                entries: vec![entry.id],
            };
            match entry.group {
                Some(group) => {
                    if let Some(&at) = by_group.get(&(entry.category, group)) {
                        collections[at].entries.push(entry.id);
                    } else {
                        by_group.insert((entry.category, group), collections.len());
                        collections.push(new(entry));
                    }
                }
                None => collections.push(new(entry)),
            }
        }
        self.collections = collections;
    }

    /// `ClientRecipeBook.getCollection`: a search tab lists its book's categories
    /// in the order of the book's tabs (`SearchRecipeBookCategory.includedCategories`).
    pub fn collections(&self, tab: Tab) -> impl Iterator<Item = &Collection> {
        let order = match tab {
            Tab::Search(book) => Tab::of(book),
            Tab::Category(_) => Vec::new(),
        };
        let rank = |c: &Collection| {
            order
                .iter()
                .position(|t| *t == Tab::Category(c.category))
                .unwrap_or(order.len())
        };
        let mut listed: Vec<&Collection> = self
            .collections
            .iter()
            .filter(|c| tab.includes(c.category, c.search))
            .collect();
        listed.sort_by_key(|c| rank(c));
        listed.into_iter()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.collections.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.collections.is_empty()
    }

    /// The recipes of `collection` the stock can craft (one without requirements never is).
    #[must_use]
    pub fn craftable<'a>(&'a self, collection: &'a Collection, stock: &Stock) -> Vec<&'a Entry> {
        collection
            .entries
            .iter()
            .filter_map(|id| self.get(*id))
            .filter(|e| e.requirements.as_ref().is_some_and(|r| stock.can_craft(r)))
            .collect()
    }
}

/// What a recipe makes, to tell a layer's recipe from the server's.
fn result_key(entry: &Entry) -> (Category, Vec<u16>) {
    let mut ids: Vec<u16> = entry
        .display
        .result()
        .stacks()
        .iter()
        .map(|s| s.item.id)
        .collect();
    ids.sort_unstable();
    (entry.category, ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipes::display::SlotDisplay;
    use crate::recipes::vanilla_display::Stonecutter;
    use pumpkin_data::item::Item;

    fn entry(id: i32, category: Category, group: Option<i32>, result: &'static Item) -> Entry {
        Entry {
            id: RecipeId(id),
            display: RecipeDisplay::new(Stonecutter {
                input: SlotDisplay::empty(),
                result: SlotDisplay::item(result),
                station: SlotDisplay::empty(),
            }),
            group,
            category,
            requirements: Some(vec![ItemSet::Items(vec![&Item::OAK_PLANKS])]),
        }
    }

    #[test]
    fn recipes_of_one_group_share_a_collection_and_tabs_filter() {
        let mut book = RecipeBook::default();
        book.add(entry(
            0,
            Category::CRAFTING_MISC,
            Some(1),
            &Item::OAK_BUTTON,
        ));
        book.add(entry(
            1,
            Category::CRAFTING_MISC,
            Some(1),
            &Item::BIRCH_BUTTON,
        ));
        book.add(entry(2, Category::CRAFTING_MISC, None, &Item::STICK));
        book.add(entry(3, Category::FURNACE_FOOD, None, &Item::COOKED_BEEF));
        book.rebuild();
        assert_eq!(book.collections(Tab::Search(BookType::CRAFTING)).count(), 2);
        assert_eq!(book.collections(Tab::Search(BookType::FURNACE)).count(), 1);
        let grouped = book
            .collections(Tab::Category(Category::CRAFTING_MISC))
            .next()
            .unwrap();
        assert_eq!(grouped.entries, [RecipeId(0), RecipeId(1)]);
        book.remove(RecipeId(0));
        book.rebuild();
        let grouped = book
            .collections(Tab::Category(Category::CRAFTING_MISC))
            .next()
            .unwrap();
        assert_eq!(grouped.entries, [RecipeId(1)]);
    }

    #[test]
    fn the_search_tab_lists_categories_in_tab_order() {
        let mut book = RecipeBook::default();
        book.add(entry(
            0,
            Category::CRAFTING_BUILDING_BLOCKS,
            None,
            &Item::STONE_SLAB,
        ));
        book.add(entry(1, Category::CRAFTING_REDSTONE, None, &Item::LEVER));
        book.add(entry(2, Category::CRAFTING_MISC, None, &Item::STICK));
        book.add(entry(
            3,
            Category::CRAFTING_EQUIPMENT,
            None,
            &Item::WOODEN_SWORD,
        ));
        book.rebuild();
        let order: Vec<_> = book
            .collections(Tab::Search(BookType::CRAFTING))
            .map(|c| c.category)
            .collect();
        assert_eq!(
            order,
            [
                Category::CRAFTING_EQUIPMENT,
                Category::CRAFTING_BUILDING_BLOCKS,
                Category::CRAFTING_MISC,
                Category::CRAFTING_REDSTONE,
            ]
        );
    }

    #[test]
    fn a_stack_counts_once_per_item_it_holds() {
        let planks = ItemSet::Items(vec![&Item::OAK_PLANKS, &Item::BIRCH_PLANKS]);
        let stick = ItemSet::Items(vec![&Item::STICK]);
        let have = |stacks: &[ItemStack]| Stock::from_stacks(stacks);
        let oak = |n| ItemStack::new(n, &Item::OAK_PLANKS);
        assert!(!have(&[oak(1)]).can_craft(&[planks.clone(), planks.clone()]));
        assert!(have(&[oak(2)]).can_craft(&[planks.clone(), planks.clone()]));
        let birch = ItemStack::new(1, &Item::BIRCH_PLANKS);
        assert!(have(&[oak(1), birch]).can_craft(&[planks.clone(), planks.clone()]));
        assert!(!have(&[oak(2)]).can_craft(&[planks, stick]));
    }

    #[test]
    fn a_requirement_moves_off_an_item_another_needs() {
        let either = ItemSet::Items(vec![&Item::OAK_PLANKS, &Item::BIRCH_PLANKS]);
        let oak = ItemSet::Items(vec![&Item::OAK_PLANKS]);
        let stock = Stock::from_stacks(&[
            ItemStack::new(1, &Item::OAK_PLANKS),
            ItemStack::new(1, &Item::BIRCH_PLANKS),
        ]);
        assert!(stock.can_craft(&[either, oak]));
    }
}
