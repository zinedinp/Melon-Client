//! A server-opened menu (an `AbstractContainerMenu` that isn't the player's own).

use super::Inventory;
use super::bundle::{self, BundleSound, Override};
use super::{
    Click, ClickType, Drag, HOTBAR_SLOTS, MAIN_SLOTS, OUTSIDE, shrink, split_slot, stacks_equal,
};
use crate::item_model::KeyedStack;
use melon_assets::text::StyledText;
use miraculix::cast::Cast;
use pumpkin_data::item_stack::ItemStack;

/// What a click reads of the clicking player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clicker {
    /// `Player.hasInfiniteMaterials`.
    pub infinite_materials: bool,
    /// `Player.experienceLevel`, from `ClientboundSetExperiencePacket`.
    pub experience_level: i32,
}

/// Player inventory portion of every vanilla container: 27 main + 9 hotbar.
pub const PLAYER_SLOTS: usize = 36;

/// What a mount's screen shows besides its slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MountLook {
    /// The tracked entity drawn on the left.
    pub entity: i32,
    /// `shouldRenderSaddleSlot`.
    pub saddle: bool,
    /// `shouldRenderArmorSlot`.
    pub armor: bool,
    /// `NautilusInventoryScreen` has its own sheet.
    pub nautilus: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerKind {
    Generic {
        rows: u8,
    },
    Hopper,
    Dispenser,
    Crafting,
    Furnace,
    BlastFurnace,
    Smoker,
    Anvil,
    Grindstone,
    Smithing,
    Cartography,
    Loom,
    Stonecutter,
    Brewing,
    Beacon,
    Enchantment,
    Merchant,
    /// A horse's, donkey's, llama's or nautilus' inventory.
    Mount {
        columns: u8,
        look: MountLook,
    },
    /// Known window type we don't lay out: still closable.
    Unsupported,
}

impl ContainerKind {
    /// `MenuType` network id, the registry order `pumpkin_data` generates (26.4 put `jukebox`
    /// before `anvil`).
    #[must_use]
    pub fn from_window_type(id: i32) -> Self {
        use pumpkin_data::screen::WindowType as W;
        let is = |window: W| id == window as i32;
        if is(W::Generic9x1) {
            Self::Generic { rows: 1 }
        } else if is(W::Generic9x2) {
            Self::Generic { rows: 2 }
        } else if is(W::Generic9x3) || is(W::ShulkerBox) {
            Self::Generic { rows: 3 }
        } else if is(W::Generic9x4) {
            Self::Generic { rows: 4 }
        } else if is(W::Generic9x5) {
            Self::Generic { rows: 5 }
        } else if is(W::Generic9x6) {
            Self::Generic { rows: 6 }
        } else if is(W::Generic3x3) {
            Self::Dispenser
        } else if is(W::Anvil) {
            Self::Anvil
        } else if is(W::Beacon) {
            Self::Beacon
        } else if is(W::BlastFurnace) {
            Self::BlastFurnace
        } else if is(W::BrewingStand) {
            Self::Brewing
        } else if is(W::Crafting) {
            Self::Crafting
        } else if is(W::Enchantment) {
            Self::Enchantment
        } else if is(W::Furnace) {
            Self::Furnace
        } else if is(W::Grindstone) {
            Self::Grindstone
        } else if is(W::Hopper) {
            Self::Hopper
        } else if is(W::Loom) {
            Self::Loom
        } else if is(W::Merchant) {
            Self::Merchant
        } else if is(W::Smithing) {
            Self::Smithing
        } else if is(W::Smoker) {
            Self::Smoker
        } else if is(W::CartographyTable) {
            Self::Cartography
        } else if is(W::Stonecutter) {
            Self::Stonecutter
        } else {
            Self::Unsupported
        }
    }

    /// The `MenuType` name of the menu (`minecraft:crafting`...); `None`
    /// for a mount's inventory, which has none.
    #[must_use]
    pub const fn menu_id(self) -> Option<&'static str> {
        Some(match self {
            Self::Generic { rows: 1 } => "minecraft:generic_9x1",
            Self::Generic { rows: 2 } => "minecraft:generic_9x2",
            Self::Generic { rows: 3 } => "minecraft:generic_9x3",
            Self::Generic { rows: 4 } => "minecraft:generic_9x4",
            Self::Generic { rows: 5 } => "minecraft:generic_9x5",
            Self::Generic { .. } => "minecraft:generic_9x6",
            Self::Hopper => "minecraft:hopper",
            Self::Dispenser => "minecraft:generic_3x3",
            Self::Crafting => "minecraft:crafting",
            Self::Furnace => "minecraft:furnace",
            Self::BlastFurnace => "minecraft:blast_furnace",
            Self::Smoker => "minecraft:smoker",
            Self::Anvil => "minecraft:anvil",
            Self::Grindstone => "minecraft:grindstone",
            Self::Smithing => "minecraft:smithing",
            Self::Cartography => "minecraft:cartography_table",
            Self::Loom => "minecraft:loom",
            Self::Stonecutter => "minecraft:stonecutter",
            Self::Brewing => "minecraft:brewing_stand",
            Self::Beacon => "minecraft:beacon",
            Self::Enchantment => "minecraft:enchantment",
            Self::Merchant => "minecraft:merchant",
            Self::Mount { .. } | Self::Unsupported => return None,
        })
    }

    /// The slots of the menu's own container, before the player's 36.
    #[must_use]
    pub fn container_slots(self) -> usize {
        match self {
            Self::Generic { rows } => usize::from(rows) * 9,
            Self::Hopper | Self::Brewing => 5,
            Self::Dispenser => 9,
            Self::Crafting => 10,
            Self::Furnace
            | Self::BlastFurnace
            | Self::Smoker
            | Self::Anvil
            | Self::Grindstone
            | Self::Cartography
            | Self::Merchant => 3,
            Self::Smithing | Self::Loom => 4,
            Self::Stonecutter | Self::Enchantment => 2,
            Self::Beacon => 1,
            Self::Mount { columns, .. } => 2 + usize::from(columns) * 3,
            Self::Unsupported => 0,
        }
    }

    #[must_use]
    pub fn slot_count(self) -> usize {
        match self {
            Self::Unsupported => 0,
            other => other.container_slots() + PLAYER_SLOTS,
        }
    }

    /// The menu's output slot, which nothing may be placed in.
    #[must_use]
    pub fn result_slot(self) -> Option<usize> {
        match self {
            Self::Crafting => Some(0),
            Self::Furnace
            | Self::BlastFurnace
            | Self::Smoker
            | Self::Anvil
            | Self::Grindstone
            | Self::Cartography
            | Self::Merchant => Some(2),
            Self::Smithing | Self::Loom => Some(3),
            Self::Stonecutter => Some(1),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_result(self, slot: usize) -> bool {
        self.result_slot() == Some(slot)
    }

    /// Whether `quickMoveStack` is predicted here.
    pub(crate) fn predicts_quick_move(self) -> bool {
        matches!(
            self,
            Self::Generic { .. } | Self::Hopper | Self::Dispenser | Self::Crafting
        )
    }
}

/// The open menu's slots and `stateId`.
pub struct OpenContainer {
    pub id: i32,
    pub kind: ContainerKind,
    pub title: StyledText,
    pub slots: Vec<KeyedStack>,
    pub state_id: i32,
    /// `ContainerData`, as `ClientboundContainerSetDataPacket` sets it.
    data: Vec<i16>,
    /// A trader's offers (`ClientboundMerchantOffersPacket`).
    pub trades: Option<super::merchant::Offers>,
    /// What the payment slots pay for (`MerchantContainer`).
    pub(super) payment: super::merchant::Payment,
    drag: Option<Drag>,
}

impl OpenContainer {
    pub fn new(id: i32, kind: ContainerKind, title: impl Into<StyledText>) -> Self {
        let n = kind.slot_count();
        Self {
            id,
            kind,
            title: title.into(),
            slots: vec![KeyedStack::default(); n],
            state_id: 0,
            data: Vec::new(),
            trades: None,
            payment: super::merchant::Payment::default(),
            drag: None,
        }
    }

    /// `AbstractContainerMenu.setData`.
    pub fn set_data(&mut self, id: usize, value: i16) {
        if self.data.len() <= id {
            self.data.resize(id + 1, 0);
        }
        self.data[id] = value;
    }

    /// Data slot `id`, `0` until the server sets it.
    #[must_use]
    pub fn data(&self, id: usize) -> i16 {
        self.data.get(id).copied().unwrap_or(0)
    }

    pub fn set_all(&mut self, state_id: i32, slots: Vec<ItemStack>) {
        self.state_id = state_id;
        for (slot, item) in self.slots.iter_mut().zip(slots) {
            slot.set(item);
        }
        self.match_payment();
    }

    pub fn set_slot(&mut self, state_id: i32, slot: i16, item: ItemStack) {
        self.state_id = state_id;
        if let Some(target) = usize::try_from(slot)
            .ok()
            .and_then(|s| self.slots.get_mut(s))
        {
            target.set(item);
            if slot < 2 {
                self.payment_changed();
            }
        }
    }

    /// Player-inventory slice (last 36), for copying into the HUD inventory.
    pub(crate) fn player_slots(&self) -> Option<&[KeyedStack]> {
        let n = self.slots.len();
        (n >= PLAYER_SLOTS).then(|| &self.slots[n - PLAYER_SLOTS..])
    }

    /// Copies the player's main inventory and hotbar into the last 36 slots.
    pub fn copy_player_from(&mut self, inventory: &Inventory) {
        let Some(start) = self.slots.len().checked_sub(PLAYER_SLOTS) else {
            return;
        };
        for i in 0..27 {
            self.slots[start + i] = inventory.slots()[MAIN_SLOTS.start + i].clone();
        }
        for i in 0..9 {
            self.slots[start + 27 + i] = inventory.slots()[HOTBAR_SLOTS.start + i].clone();
        }
    }

    /// Writes the last 36 slots back into the player's own inventory.
    pub fn copy_player_into(&self, inventory: &mut Inventory) {
        let Some(player) = self.player_slots() else {
            return;
        };
        let (main, hotbar) = player.split_at(27);
        inventory.slots_mut()[MAIN_SLOTS].clone_from_slice(main);
        inventory.slots_mut()[HOTBAR_SLOTS].clone_from_slice(&hotbar[..9]);
    }

    pub fn click(
        &mut self,
        slot: i16,
        button: i8,
        kind: ClickType,
        clicker: Clicker,
        carried: &mut ItemStack,
    ) -> Click {
        let creative = clicker.infinite_materials;
        let before = self.slots.clone();
        let index = usize::try_from(slot).ok().filter(|&i| i < self.slots.len());
        if kind != ClickType::QuickCraft {
            self.drag = None;
        }
        let mut sound = None;
        match kind {
            ClickType::Pickup => sound = self.pickup(slot, button, clicker, carried),
            ClickType::QuickMove => {
                if let Some(index) = index {
                    self.quick_move(index);
                }
            }
            ClickType::Swap => {
                if let Some(index) = index {
                    self.swap(index, button);
                }
            }
            ClickType::Clone => {
                if let Some(index) = index
                    && creative
                    && carried.is_empty()
                    && !self.slots[index].is_empty()
                {
                    let stack = &self.slots[index];
                    *carried = stack.copy_with_count(stack.get_max_stack_size());
                }
            }
            ClickType::Throw => {
                if let Some(index) = index
                    && carried.is_empty()
                {
                    if self.is_trade_result(index) {
                        self.throw_trade(button == 1);
                    } else {
                        let stack = &mut self.slots[index];
                        let count = if button == 1 { stack.item_count } else { 1 };
                        shrink(stack, count);
                    }
                }
            }
            ClickType::QuickCraft => self.quick_craft(slot, button, creative, carried),
            ClickType::PickupAll => {
                if let Some(index) = index {
                    self.pickup_all(index, carried);
                }
            }
        }
        if (0..2).any(|i| self.slots.len() > i && !stacks_equal(&before[i], &self.slots[i])) {
            self.payment_changed();
        }
        let changed: Vec<i16> = (0..self.slots.len())
            .filter(|&i| !stacks_equal(&before[i], &self.slots[i]))
            .map(Cast::wrapping_as::<i16>)
            .collect();
        Click {
            slot,
            button,
            kind,
            changed,
            sound,
        }
    }

    /// `doClick`'s `ContainerInput.PICKUP`: a bundle click's sound.
    fn pickup(
        &mut self,
        slot: i16,
        button: i8,
        clicker: Clicker,
        carried: &mut ItemStack,
    ) -> Option<BundleSound> {
        if slot == OUTSIDE {
            let count = if button == 0 { carried.item_count } else { 1 };
            shrink(carried, count);
            return None;
        }
        let index = usize::try_from(slot).ok()?;
        if index >= self.slots.len() {
            return None;
        }
        if self.is_trade_result(index) {
            return self.pickup_trade(button, carried);
        }
        // A result slot's `safeTake` crafts: left to the server.
        if self.kind.is_result(index) {
            let may_pickup = self.result_may_pickup(clicker);
            return bundle::result_click(&self.slots[index], carried, button, may_pickup);
        }
        let stack = &mut self.slots[index];
        // The menus' own `mayPlace` rules aren't known here.
        let rules = |s: &ItemStack| Some(s.get_max_stack_size());
        if let Override::Done(sound) = bundle::click(stack, carried, button, rules) {
            return sound;
        }
        let max = stack.get_max_stack_size().max(carried.get_max_stack_size());
        if stack.is_empty() {
            if !carried.is_empty() {
                let amount = if button == 0 { carried.item_count } else { 1 };
                *stack = split_slot(carried, amount.min(max)).into();
            }
        } else if carried.is_empty() {
            let amount = if button == 0 {
                stack.item_count
            } else {
                stack.item_count.div_ceil(2)
            };
            *carried = split_slot(stack, amount);
        } else if stack.are_items_and_components_equal(carried) {
            let room = max.saturating_sub(stack.item_count);
            let amount = if button == 0 {
                carried.item_count.min(room)
            } else {
                1.min(room)
            };
            stack.item_count += amount;
            shrink(carried, amount);
        } else if carried.item_count <= max {
            std::mem::swap(&mut **stack, carried);
        }
        None
    }

    /// The result slot's `Slot.mayPickup`: the anvil's `AnvilMenu.mayPickup`
    /// is a cost the player can pay, any with infinite materials.
    fn result_may_pickup(&self, clicker: Clicker) -> bool {
        if self.kind != ContainerKind::Anvil {
            return true;
        }
        let cost = i32::from(self.data(0));
        (clicker.infinite_materials || clicker.experience_level >= cost) && cost > 0
    }

    fn swap(&mut self, index: usize, button: i8) {
        if self.kind.is_result(index) && !self.is_trade_result(index) {
            return;
        }
        let n = self.slots.len();
        if n < PLAYER_SLOTS {
            return;
        }
        let hotbar_start = n - 9;
        let target = match button {
            0..=8 => hotbar_start + button.wrapping_as::<usize>(),
            _ => return,
        };
        if index == target {
            return;
        }
        if self.is_trade_result(index) {
            self.swap_trade(target);
            return;
        }
        self.slots.swap(index, target);
    }

    /// `quickMoveStack` of `ChestMenu`, `HopperMenu`, `DispenserMenu` and their kin.
    fn quick_move(&mut self, index: usize) {
        if self.kind == ContainerKind::Merchant {
            self.quick_move_trade(index);
            return;
        }
        if !self.kind.predicts_quick_move()
            || self.slots[index].is_empty()
            || self.kind.is_result(index)
        {
            return;
        }
        let n = self.slots.len();
        if n < PLAYER_SLOTS {
            return;
        }
        let container = self.kind.container_slots();
        let mut moving = self.slots[index].take();
        if index < container {
            self.move_into(&mut moving, container..n, true);
        } else if self.kind == ContainerKind::Crafting {
            let hotbar = n - 9;
            if !self.move_into(&mut moving, 1..container, false) {
                let other = if index < hotbar {
                    hotbar..n
                } else {
                    container..hotbar
                };
                self.move_into(&mut moving, other, false);
            }
        } else {
            self.move_into(&mut moving, 0..container, false);
        }
        self.slots[index] = moving.into();
    }

    /// `AbstractContainerMenu.moveItemStackTo`.
    pub(super) fn move_into(
        &mut self,
        moving: &mut ItemStack,
        targets: std::ops::Range<usize>,
        backwards: bool,
    ) -> bool {
        let order = |targets: std::ops::Range<usize>| -> Vec<usize> {
            if backwards {
                targets.rev().collect()
            } else {
                targets.collect()
            }
        };
        let before = moving.item_count;
        if moving.is_stackable() {
            for i in order(targets.clone()) {
                if moving.is_empty() {
                    break;
                }
                if self.kind.is_result(i) {
                    continue;
                }
                let target = &mut self.slots[i];
                if !target.is_empty() && target.are_items_and_components_equal(moving) {
                    let max = target.get_max_stack_size();
                    let amount = moving.item_count.min(max.saturating_sub(target.item_count));
                    target.item_count += amount;
                    shrink(moving, amount);
                }
            }
        }
        if !moving.is_empty() {
            for i in order(targets) {
                if self.kind.is_result(i) || !self.slots[i].is_empty() {
                    continue;
                }
                let max = moving.get_max_stack_size();
                let count = moving.item_count.min(max);
                self.slots[i] = split_slot(moving, count).into();
                break;
            }
        }
        moving.is_empty() || moving.item_count != before
    }

    fn pickup_all(&mut self, index: usize, carried: &mut ItemStack) {
        // `MerchantMenu.canTakeItemForPickAll` allows none.
        if carried.is_empty() || self.kind == ContainerKind::Merchant {
            return;
        }
        let max = carried.get_max_stack_size();
        for i in 0..self.slots.len() {
            if i == index || self.kind.is_result(i) {
                continue;
            }
            if carried.item_count >= max {
                break;
            }
            let stack = &mut self.slots[i];
            if stack.are_items_and_components_equal(carried) {
                let amount = stack.item_count.min(max.saturating_sub(carried.item_count));
                carried.item_count += amount;
                shrink(stack, amount);
            }
        }
    }

    fn quick_craft(&mut self, slot: i16, button: i8, creative: bool, carried: &mut ItemStack) {
        let stage = button & 3;
        let kind = (button >> 2) & 3;
        match stage {
            0 => {
                let valid = kind == 0 || kind == 1 || (kind == 2 && creative);
                self.drag = (valid && !carried.is_empty()).then(|| Drag {
                    kind,
                    slots: Vec::new(),
                });
            }
            1 => {
                if let Ok(index) = usize::try_from(slot)
                    && let Some(drag) = &self.drag
                    && !drag.slots.contains(&index)
                    && index < self.slots.len()
                    && !self.kind.is_result(index)
                    && let Some(drag) = &mut self.drag
                {
                    drag.slots.push(index);
                }
            }
            2 => {
                let Some(drag) = self.drag.take() else { return };
                if drag.slots.is_empty() || carried.is_empty() {
                    return;
                }
                let n = drag.slots.len().wrapping_as::<u8>();
                let each = match drag.kind {
                    0 => carried.item_count / n.max(1),
                    1 => 1,
                    2 if creative => carried.get_max_stack_size(),
                    _ => 0,
                };
                for index in drag.slots {
                    if carried.is_empty() || each == 0 {
                        break;
                    }
                    let target = &mut self.slots[index];
                    let max = carried.get_max_stack_size();
                    if target.is_empty() {
                        *target = split_slot(carried, each.min(max)).into();
                    } else if target.are_items_and_components_equal(carried) {
                        let room = max.saturating_sub(target.item_count);
                        let amount = each.min(room).min(carried.item_count);
                        target.item_count += amount;
                        shrink(carried, amount);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
