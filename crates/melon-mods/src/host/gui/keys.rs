//! `mod-client:gui/key-mappings`: the keys the controls screen bound.

use melon_input::{Action, KeyBinds};

use crate::bindings::key_mappings;
use crate::runtime::state::HostState;

impl key_mappings::Host for HostState {
    fn bound_key(&mut self, name: String) -> Option<String> {
        bound_key(&self.shared.snapshot().binds, &name)
    }
}

/// `KeyMapping.getKey().getName()` of the mapping named `name`.
fn bound_key(binds: &KeyBinds, name: &str) -> Option<String> {
    Action::from_vanilla_name(name).map(|action| binds.get(action).name().to_owned())
}

#[cfg(test)]
mod tests {
    use melon_input::{Action, InputBind, KeyBinds};

    use super::bound_key;

    #[test]
    fn mappings_give_their_bound_key() {
        let mut binds = KeyBinds::default();
        assert_eq!(
            bound_key(&binds, "key.inventory").as_deref(),
            Some("key.keyboard.e")
        );
        assert_eq!(
            bound_key(&binds, "key.attack").as_deref(),
            Some("key.mouse.left")
        );
        binds.set(Action::Inventory, InputBind::new("key.keyboard.i"));
        assert_eq!(
            bound_key(&binds, "key.inventory").as_deref(),
            Some("key.keyboard.i")
        );
        binds.set(Action::Inventory, InputBind::unknown());
        assert_eq!(
            bound_key(&binds, "key.inventory").as_deref(),
            Some("key.keyboard.unknown")
        );
        assert_eq!(bound_key(&binds, "key.nothing"), None);
    }
}
