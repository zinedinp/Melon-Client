//! `mod-client:items/catalog`: the client's item index, the base every item
//! search uses (vanilla's creative search reads a part of it).

use crate::bindings::catalog;
use crate::runtime::state::HostState;

impl catalog::Host for HostState {
    fn revision(&mut self) -> u64 {
        melon_gui::item_index::revision()
    }

    fn entries(&mut self) -> Vec<catalog::Entry> {
        let index = melon_gui::item_index::current();
        let mods = melon_world::look::mod_names();
        index
            .entries()
            .iter()
            .map(|entry| catalog::Entry {
                stack: super::stack::to_wit(&entry.stack),
                name: entry.name().to_owned(),
                tooltip: entry.lines.iter().skip(1).cloned().collect(),
                namespace: entry.namespace.clone(),
                path: entry.path.clone(),
                mod_name: mods.name(&entry.namespace),
                max_stack: u32::from(entry.stack.get_max_stack_size()),
                tags: entry.tags.iter().map(|&t| t.to_owned()).collect(),
                tabs: entry.tabs.clone(),
                creative: entry.creative,
            })
            .collect()
    }

    fn display_name(&mut self, stack: catalog::ItemStack) -> String {
        let lang = self.shared.snapshot().lang;
        match (lang, super::stack::from_wit(&stack)) {
            (Some(lang), Some(found)) => melon_gui::hud::item_slot::display_name(&lang, &found),
            _ => stack.id,
        }
    }
}
