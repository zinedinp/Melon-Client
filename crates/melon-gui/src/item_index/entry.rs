//! One item's search texts, all lower case.

use std::borrow::Cow;

use melon_world::item_model::KeyedStack;
use melon_world::look::sources::ModNames;
use pumpkin_data::item_stack::ItemStack;

/// One stack and what finds it.
pub struct Entry {
    pub stack: KeyedStack,
    /// In the creative search tab: vanilla searches only those.
    pub creative: bool,
    /// The tooltip's lines without formatting, trimmed, none empty; the
    /// name first (`SessionSearchTrees.getTooltipLines`).
    pub lines: Vec<String>,
    pub namespace: String,
    pub path: String,
    /// Item tags, `namespace:path`: vanilla's and those mods add.
    pub tags: Vec<Cow<'static, str>>,
    /// The name of the mod behind the namespace.
    pub mod_name: String,
    /// Titles of the creative tabs that show the item.
    pub tabs: Vec<String>,
}

impl Entry {
    pub(super) fn new(
        stack: ItemStack,
        creative: bool,
        lines: Vec<String>,
        tags: Vec<Cow<'static, str>>,
        tab_titles: Vec<String>,
        mods: &ModNames,
    ) -> Self {
        let key = stack.item.registry_key;
        let (namespace, path) = key.split_once(':').unwrap_or(("minecraft", key));
        Self {
            mod_name: mods.name(namespace).to_lowercase(),
            namespace: namespace.to_lowercase(),
            path: path.to_lowercase(),
            stack: KeyedStack::new(stack),
            creative,
            lines,
            tags,
            tabs: tab_titles,
        }
    }

    /// The shown name, lower case.
    #[must_use]
    pub fn name(&self) -> &str {
        self.lines.first().map_or("", String::as_str)
    }

    /// `FullTextSearchTree.search`: a tooltip line holds `term`; with a
    /// colon, the namespace holds what is before it and the path or a
    /// line what is after.
    pub(super) fn vanilla_name_match(&self, term: &str) -> bool {
        match term.split_once(':') {
            None => self.lines.iter().any(|line| line.contains(term)),
            Some((namespace, path)) => {
                let (namespace, path) = (namespace.trim(), path.trim());
                self.namespace.contains(namespace)
                    && (self.path.contains(path) || self.lines.iter().any(|l| l.contains(path)))
            }
        }
    }

    /// `IdSearchTree.search` over the item's tags.
    pub(super) fn vanilla_tag_match(&self, term: &str) -> bool {
        fn split(tag: &str) -> (&str, &str) {
            tag.split_once(':').unwrap_or(("minecraft", tag))
        }
        match term.split_once(':') {
            None => self.tags.iter().any(|tag| split(tag).1.contains(term)),
            Some((namespace, path)) => {
                let (namespace, path) = (namespace.trim(), path.trim());
                self.tags.iter().any(|tag| split(tag).0.contains(namespace))
                    && self.tags.iter().any(|tag| split(tag).1.contains(path))
            }
        }
    }
}
