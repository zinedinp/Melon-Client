//! `mod-client:player`: the player's inventory to read, and what a module
//! may do for the player, each action behind a manifest permission.

use miraculix::cast::Cast;

use crate::bindings::{actions, inventory};
use crate::host::items::stack::{from_wit, to_wit};
use crate::runtime::state::HostState;
use crate::shared::{Action, lock};

impl inventory::Host for HostState {
    fn main(&mut self) -> Vec<inventory::ItemStack> {
        self.shared.snapshot().main.iter().map(to_wit).collect()
    }

    fn mode(&mut self) -> inventory::GameMode {
        self.shared.snapshot().mode
    }

    fn has_command(&mut self, name: String) -> bool {
        self.shared.snapshot().commands.contains(&name)
    }
}

impl actions::Host for HostState {
    fn place_recipe(&mut self, container: u32, recipe: u32, max: bool) -> Result<(), String> {
        self.require("client.inventory")?;
        self.act(Action::PlaceRecipe {
            container: container.saturating_as::<i32>(),
            recipe: recipe.saturating_as::<i32>(),
            max,
        });
        Ok(())
    }

    fn ghost(&mut self, container: u32, slots: Vec<actions::GhostSlot>) {
        let slots = slots
            .iter()
            .map(|slot| {
                let stacks = slot.stacks.iter().filter_map(from_wit).collect();
                (slot.slot.saturating_as::<usize>(), stacks)
            })
            .collect();
        self.act(Action::Ghost {
            container: container.saturating_as::<i32>(),
            slots,
        });
    }

    fn creative_slot(&mut self, slot: u32, stack: actions::ItemStack) -> Result<(), String> {
        self.require("client.inventory")?;
        if self.shared.snapshot().mode != inventory::GameMode::Creative {
            return Err("not in creative mode".to_owned());
        }
        let stack = from_wit(&stack).ok_or_else(|| format!("unknown item {}", stack.id))?;
        let slot = i16::try_from(slot).map_err(|_| format!("no slot {slot}"))?;
        self.act(Action::CreativeSlot { slot, stack });
        Ok(())
    }

    fn carry(&mut self, stack: actions::ItemStack) -> Result<(), String> {
        self.require("client.inventory")?;
        self.require_creative_menu()?;
        let stack = from_wit(&stack)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("no stack of {}", stack.id))?;
        self.act(Action::Carry(stack));
        Ok(())
    }

    fn clear_carried(&mut self) -> Result<(), String> {
        self.require("client.inventory")?;
        self.require_creative_menu()?;
        self.act(Action::ClearCarried);
        Ok(())
    }

    fn open_config(&mut self) -> Result<(), String> {
        if !self
            .mod_dir
            .join(pumpkin_mod::config::CONFIG_SCHEMA)
            .is_file()
        {
            return Err(format!("mod '{}' has no config", self.id));
        }
        *lock(&self.shared.config_request) = Some(self.id.clone());
        Ok(())
    }

    fn command(&mut self, command: String) -> Result<(), String> {
        self.require("client.command")?;
        let command = command.trim_start_matches('/').to_owned();
        if command.is_empty() || command.contains('\n') {
            return Err("not a command".to_owned());
        }
        self.act(Action::Command(command));
        Ok(())
    }

    fn sound(&mut self, id: String) {
        self.act(Action::Sound(id));
    }
}

impl HostState {
    fn act(&self, action: Action) {
        lock(&self.shared.actions).push(action);
    }

    /// `Err` unless the creative menu is open in creative mode.
    fn require_creative_menu(&self) -> Result<(), String> {
        let snapshot = self.shared.snapshot();
        let creative = snapshot
            .menu
            .as_ref()
            .is_some_and(|m| m.kind == "minecraft:creative");
        if creative && snapshot.mode == inventory::GameMode::Creative {
            Ok(())
        } else {
            Err("the creative menu is not open".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;

    use crate::bindings::{actions::Host as _, menu::Host as _};
    use crate::runtime::state::HostState;
    use crate::shared::{Action, Shared, lock};

    fn creative_menu() -> crate::bindings::menu::MenuInfo {
        let rect = crate::bindings::types::Rect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        };
        crate::bindings::menu::MenuInfo {
            kind: "minecraft:creative".to_owned(),
            title: String::new(),
            container: 0,
            slot_count: 46,
            rect,
            screen: crate::bindings::types::Size {
                width: 1.0,
                height: 1.0,
            },
            gui_scale: 1,
            left: rect,
            right: rect,
            typing: false,
        }
    }

    #[test]
    fn the_carried_stack_is_read_and_cleared_in_the_creative_menu_only() {
        let shared = Arc::new(Shared::default());
        let mut allowed = HostState::for_test("jei", &["client.inventory"], shared.clone());
        let mut denied = HostState::for_test("other", &[], shared.clone());
        shared.snapshot.write().unwrap().carried =
            Some(Arc::new(ItemStack::new(3, &Item::DIAMOND)));
        assert_eq!(allowed.carried(), None, "no menu, nothing carried");
        assert!(allowed.clear_carried().is_err(), "no creative menu");
        {
            let mut snapshot = shared.snapshot.write().unwrap();
            snapshot.menu = Some(creative_menu());
            snapshot.mode = crate::bindings::inventory::GameMode::Creative;
        }
        let carried = allowed.carried().expect("the diamonds");
        assert_eq!(
            (carried.id.as_str(), carried.count),
            ("minecraft:diamond", 3)
        );
        assert!(denied.clear_carried().is_err(), "needs client.inventory");
        allowed.clear_carried().expect("cleared");
        assert!(matches!(
            lock(&shared.actions).as_slice(),
            [Action::ClearCarried]
        ));
        shared.snapshot.write().unwrap().mode = crate::bindings::inventory::GameMode::Survival;
        assert!(allowed.clear_carried().is_err(), "not in creative mode");
    }
}
