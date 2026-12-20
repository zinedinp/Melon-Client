//! Every item's search texts, built once per language on all cores
//! (vanilla `SessionSearchTrees`): searched the vanilla way
//! ([`ItemIndex::vanilla_names`], [`ItemIndex::vanilla_tags`]), and handed
//! whole to client mods as the item catalog.

mod entry;

pub use entry::Entry;

use std::borrow::Cow;

use crate::hud::item_slot;
use melon_assets::i18n::Lang;
use melon_world::creative_tabs::{self, CreativeTab, TabType};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

/// The items' search texts in one language.
#[derive(Default)]
pub struct ItemIndex {
    entries: Vec<Entry>,
    /// How many of the first entries are shown to everyone, not only to operators.
    for_all: usize,
    /// Each item's entries.
    by_item: FxHashMap<u16, Vec<usize>>,
}

static CURRENT: RwLock<Option<Arc<ItemIndex>>> = RwLock::new(None);
/// Counts [`rebuild`]s.
static REVISION: AtomicU64 = AtomicU64::new(0);

/// Builds the index anew in `lang`, from the tabs active now.
pub fn rebuild(lang: &Lang) {
    let index = Arc::new(ItemIndex::build(lang, creative_tabs::tabs()));
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = Some(index);
    REVISION.fetch_add(1, Ordering::Release);
}

/// Changes with every [`rebuild`].
#[must_use]
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

/// The index [`rebuild`] made last; empty before.
#[must_use]
pub fn current() -> Arc<ItemIndex> {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_default()
}

impl ItemIndex {
    /// The search tab's items, then every other registered item, each
    /// with its texts made on all cores.
    #[must_use]
    pub fn build(lang: &Lang, tabs: &[CreativeTab]) -> Self {
        let stacks = all_stacks(tabs);
        let tags_by_item = item_tags();
        let mods = melon_world::look::mod_names();
        // Item ids per titled tab, for `%`.
        let tab_items: Vec<(String, FxHashSet<u16>)> = tabs
            .iter()
            .filter(|tab| matches!(tab.kind, TabType::Category))
            .map(|tab| {
                let title = lang.get_dynamic(&tab.title).to_lowercase();
                (title, tab.items.iter().map(|s| s.item.id).collect())
            })
            .collect();
        let entries = stacks
            .into_par_iter()
            .map(|(stack, creative)| {
                let lines = tooltip_texts(lang, &stack);
                let tabs = tab_items
                    .iter()
                    .filter(|(_, ids)| ids.contains(&stack.item.id))
                    .map(|(title, _)| title.clone())
                    .collect();
                let item_tags = tags_by_item
                    .get(&stack.item.id)
                    .cloned()
                    .unwrap_or_default();
                Entry::new(stack, creative, lines, item_tags, tabs, &mods)
            })
            .collect::<Vec<Entry>>();
        let mut by_item: FxHashMap<u16, Vec<usize>> = FxHashMap::default();
        for (i, entry) in entries.iter().enumerate() {
            by_item.entry(entry.stack.item.id).or_default().push(i);
        }
        let for_all = search_tab(tabs).map_or(0, |tab| tab.operator_from);
        Self {
            entries,
            for_all,
            by_item,
        }
    }

    /// The entry of exactly `stack`, if listed.
    #[must_use]
    pub fn entry_of(&self, stack: &ItemStack) -> Option<&Entry> {
        self.by_item
            .get(&stack.item.id)?
            .iter()
            .map(|&i| &self.entries[i])
            .find(|entry| entry.stack.are_items_and_components_equal(stack))
    }

    /// [`Self::vanilla_names`] for any `stack` (a recipe's result,
    /// `SessionSearchTrees.updateRecipes`); `term` lower case.
    #[must_use]
    pub fn vanilla_stack_match(&self, lang: &Lang, stack: &ItemStack, term: &str) -> bool {
        match self.entry_of(stack) {
            Some(entry) => entry.vanilla_name_match(term),
            None => Entry::new(
                stack.clone(),
                false,
                tooltip_texts(lang, stack),
                Vec::new(),
                Vec::new(),
                &melon_world::look::sources::ModNames::default(),
            )
            .vanilla_name_match(term),
        }
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// What the search tab has, with the items only for operators or without.
    fn creative(&self, operator: bool) -> impl Iterator<Item = &Entry> + '_ {
        let shown = if operator {
            &self.entries
        } else {
            &self.entries[..self.for_all]
        };
        shown.iter().filter(|entry| entry.creative)
    }

    /// `creativeNameSearch().search(term)`: the search tab's items whose
    /// tooltip holds `term`; `namespace:path` also matches ids.
    pub fn vanilla_names(&self, term: &str, operator: bool) -> impl Iterator<Item = &Entry> + '_ {
        let term = term.to_lowercase();
        self.creative(operator)
            .filter(move |entry| entry.vanilla_name_match(&term))
    }

    /// `creativeTagSearch().search(term)`: the search tab's items with a
    /// tag that matches `term` (`#` already cut off).
    pub fn vanilla_tags(&self, term: &str, operator: bool) -> impl Iterator<Item = &Entry> + '_ {
        let term = term.to_lowercase();
        self.creative(operator)
            .filter(move |entry| entry.vanilla_tag_match(&term))
    }
}

/// `SessionSearchTrees.getTooltipLines`, lower case.
fn tooltip_texts(lang: &Lang, stack: &ItemStack) -> Vec<String> {
    item_slot::tooltip_lines(lang, stack)
        .iter()
        .map(|line| line.to_plain().trim().to_lowercase())
        .filter(|line| !line.is_empty())
        .collect()
}

/// `CreativeModeTabs.searchTab`.
fn search_tab(tabs: &[CreativeTab]) -> Option<&CreativeTab> {
    tabs.iter().find(|tab| tab.kind == TabType::Search)
}

/// The search tab's stacks (`true`), then each registered item missing
/// from it (`false`).
fn all_stacks(tabs: &[CreativeTab]) -> Vec<(ItemStack, bool)> {
    let search: &[ItemStack] = search_tab(tabs).map_or(&[], |tab| tab.items.as_slice());
    let shown: FxHashSet<u16> = search.iter().map(|s| s.item.id).collect();
    let mut stacks: Vec<(ItemStack, bool)> = search.iter().map(|s| (s.clone(), true)).collect();
    stacks.extend(
        (1..)
            .map_while(Item::from_id)
            .filter(|item| !shown.contains(&item.id))
            .map(|item| (ItemStack::new(1, item), false)),
    );
    stacks
}

/// The item tags each item is in, by item id, as bound: vanilla's with
/// what mods add and remove, and the tags mods make
/// (`pumpkin_data::extra::tags`).
fn item_tags() -> FxHashMap<u16, Vec<Cow<'static, str>>> {
    use pumpkin_data::tag::RegistryKey;
    let mut by_item: FxHashMap<u16, Vec<Cow<'static, str>>> = FxHashMap::default();
    for (name, ids) in pumpkin_data::extra::tags::all(RegistryKey::Item) {
        for &id in ids {
            by_item.entry(id).or_default().push(name.clone());
        }
    }
    for tags in by_item.values_mut() {
        tags.sort_unstable();
    }
    by_item
}

#[cfg(test)]
mod tests;
