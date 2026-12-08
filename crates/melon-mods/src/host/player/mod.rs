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
        let snapshot = self.shared.snapshot();
        let creative = snapshot
            .menu
            .as_ref()
            .is_some_and(|m| m.kind == "minecraft:creative");
        if !creative || snapshot.mode != inventory::GameMode::Creative {
            return Err("the creative menu is not open".to_owned());
        }
        let stack = from_wit(&stack)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("no stack of {}", stack.id))?;
        self.act(Action::Carry(stack));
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
}
