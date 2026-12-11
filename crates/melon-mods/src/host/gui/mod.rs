//! `mod-client:gui`.

use crate::bindings::{clipboard, menu, panel, types};
use crate::runtime::state::HostState;

pub(crate) mod keys;
pub(crate) mod text;
pub(crate) mod text_field;

impl types::Host for HostState {}

impl menu::Host for HostState {
    fn current(&mut self) -> Option<menu::MenuInfo> {
        self.shared.snapshot().menu
    }

    fn slots(&mut self) -> Vec<menu::ItemStack> {
        let snapshot = self.shared.snapshot();
        if snapshot.menu.is_none() {
            return Vec::new();
        }
        snapshot
            .menu_slots
            .iter()
            .map(crate::host::items::stack::to_wit)
            .collect()
    }

    fn carried(&mut self) -> Option<menu::ItemStack> {
        let snapshot = self.shared.snapshot();
        snapshot.menu.as_ref()?;
        snapshot
            .carried
            .filter(|stack| !stack.is_empty())
            .map(|stack| crate::host::items::stack::to_wit(&stack))
    }
}

impl clipboard::Host for HostState {
    fn set(&mut self, text: String) {
        melon_base::platform::copy_to_clipboard(&text);
    }
}

impl panel::Host for HostState {
    fn set(&mut self, layer: panel::Layer, content: panel::Content) {
        self.shared
            .set_panel(self.module, layer_index(layer), Some(content));
    }

    fn clear(&mut self, layer: panel::Layer) {
        self.shared.set_panel(self.module, layer_index(layer), None);
    }
}

/// Beside the menu 0, over it 1.
pub(crate) const fn layer_index(layer: panel::Layer) -> usize {
    match layer {
        panel::Layer::BesideMenu => 0,
        panel::Layer::OverMenu => 1,
    }
}
