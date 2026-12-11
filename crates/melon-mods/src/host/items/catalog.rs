//! `mod-client:items/catalog`: the client's item index, the base every item
//! search uses (vanilla's creative search reads a part of it), and the fluids.

use crate::bindings::catalog;
use crate::runtime::state::HostState;

use super::fluids;

impl catalog::Host for HostState {
    fn revision(&mut self) -> u64 {
        melon_gui::item_index::revision()
    }

    fn entries(&mut self) -> Vec<catalog::Entry> {
        let index = melon_gui::item_index::current();
        let mods = melon_world::look::mod_names();
        let colors = match self.shared.snapshot().assets_root {
            Some(root) => {
                let stacks: Vec<_> = index.entries().iter().map(|e| &*e.stack).collect();
                super::colors::of_stacks(&self.shared.colors, &root, &stacks)
            }
            None => Vec::new(),
        };
        index
            .entries()
            .iter()
            .enumerate()
            .map(|(i, entry)| catalog::Entry {
                stack: super::stack::to_wit(&entry.stack),
                name: entry.name().to_owned(),
                tooltip: entry.lines.iter().skip(1).cloned().collect(),
                namespace: entry.namespace.clone(),
                path: entry.path.clone(),
                mod_name: mods.name(&entry.namespace),
                max_stack: u32::from(entry.stack.get_max_stack_size()),
                tags: entry.tags.iter().map(ToString::to_string).collect(),
                tabs: entry.tabs.clone(),
                creative: entry.creative,
                colors: colors.get(i).map_or_else(Vec::new, |c| c.to_vec()),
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

    fn fluids(&mut self) -> Vec<catalog::FluidEntry> {
        let snapshot = self.shared.snapshot();
        let mods = melon_world::look::mod_names();
        fluids::sources()
            .map(|fluid| {
                let id = fluids::id_of(fluid);
                let (namespace, path) = fluids::split(&id);
                catalog::FluidEntry {
                    name: fluids::name(snapshot.lang.as_deref(), &id).to_lowercase(),
                    namespace: namespace.to_owned(),
                    path: path.to_owned(),
                    mod_name: mods.name(namespace),
                    tags: fluids::tags(fluid),
                    color: fluids::color(snapshot.assets_root.as_deref(), &id),
                    bucket: fluids::bucket(&id).as_ref().map(super::stack::to_wit),
                    id,
                }
            })
            .collect()
    }
}
