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
    }

    pub fn set_slot(&mut self, state_id: i32, slot: i16, item: ItemStack) {
        self.state_id = state_id;
        if let Some(target) = usize::try_from(slot)
            .ok()
            .and_then(|s| self.slots.get_mut(s))
        {
            target.set(item);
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
                    let stack = &mut self.slots[index];
                    let count = if button == 1 { stack.item_count } else { 1 };
                    shrink(stack, count);
                }
            }
            ClickType::QuickCraft => self.quick_craft(slot, button, creative, carried),
            ClickType::PickupAll => {
                if let Some(index) = index {
                    self.pickup_all(index, carried);
                }
            }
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
        if self.kind.is_result(index) {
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
        self.slots.swap(index, target);
    }

    /// `quickMoveStack` of `ChestMenu`, `HopperMenu`, `DispenserMenu` and their kin.
    fn quick_move(&mut self, index: usize) {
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
    fn move_into(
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
        if carried.is_empty() {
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
mod tests {
    use super::*;
    use crate::inventory::{Inventory, empty};
    use melon_assets::text::{StyledText, colors};
    use pumpkin_data::data_component_impl::BundleContentsImpl;
    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;

    #[test]
    fn the_window_title_keeps_its_colour() {
        let title = StyledText::colored("Warps", colors::GOLD);
        let menu = OpenContainer::new(1, ContainerKind::Generic { rows: 3 }, title);
        assert_eq!(menu.title.to_plain(), "Warps");
        assert_eq!(menu.title.spans[0].style.color, Some(colors::GOLD));
    }

    #[test]
    fn window_types_map_to_layouts() {
        use pumpkin_data::screen::WindowType as W;
        let kind = |window: W| ContainerKind::from_window_type(window as i32);
        assert_eq!(kind(W::Generic9x3), ContainerKind::Generic { rows: 3 });
        assert_eq!(kind(W::Generic9x6), ContainerKind::Generic { rows: 6 });
        assert_eq!(kind(W::Generic3x3), ContainerKind::Dispenser);
        assert_eq!(kind(W::Crafting), ContainerKind::Crafting);
        assert_eq!(kind(W::Hopper), ContainerKind::Hopper);
        assert_eq!(kind(W::ShulkerBox), ContainerKind::Generic { rows: 3 });
        assert_eq!(kind(W::Jukebox), ContainerKind::Unsupported);
        assert_eq!(
            ContainerKind::from_window_type(99),
            ContainerKind::Unsupported
        );
    }

    #[test]
    fn the_26_4_menu_ids_put_the_jukebox_before_the_anvil() {
        assert_eq!(ContainerKind::from_window_type(9), ContainerKind::Anvil);
        assert_eq!(
            ContainerKind::from_window_type(25),
            ContainerKind::Stonecutter
        );
    }

    #[test]
    fn every_menu_type_the_server_opens_has_its_vanilla_slot_count() {
        use pumpkin_data::screen::WindowType as W;
        let expected = [
            (W::Anvil, ContainerKind::Anvil, 3),
            (W::Beacon, ContainerKind::Beacon, 1),
            (W::BlastFurnace, ContainerKind::BlastFurnace, 3),
            (W::BrewingStand, ContainerKind::Brewing, 5),
            (W::Enchantment, ContainerKind::Enchantment, 2),
            (W::Furnace, ContainerKind::Furnace, 3),
            (W::Grindstone, ContainerKind::Grindstone, 3),
            (W::Loom, ContainerKind::Loom, 4),
            (W::Merchant, ContainerKind::Merchant, 3),
            (W::Smithing, ContainerKind::Smithing, 4),
            (W::Smoker, ContainerKind::Smoker, 3),
            (W::CartographyTable, ContainerKind::Cartography, 3),
            (W::Stonecutter, ContainerKind::Stonecutter, 2),
        ];
        for (window, kind, slots) in expected {
            assert_eq!(
                ContainerKind::from_window_type(window as i32),
                kind,
                "{window:?}"
            );
            assert_eq!(kind.container_slots(), slots, "{kind:?}");
            assert_eq!(kind.slot_count(), slots + PLAYER_SLOTS, "{kind:?}");
        }
    }

    #[test]
    fn the_output_slot_is_the_last_of_the_menus_own_inputs() {
        for kind in [
            ContainerKind::Furnace,
            ContainerKind::Anvil,
            ContainerKind::Grindstone,
            ContainerKind::Smithing,
            ContainerKind::Cartography,
            ContainerKind::Loom,
            ContainerKind::Stonecutter,
            ContainerKind::Merchant,
        ] {
            assert_eq!(
                kind.result_slot(),
                Some(kind.container_slots() - 1),
                "{kind:?}"
            );
        }
        assert_eq!(ContainerKind::Crafting.result_slot(), Some(0));
        assert_eq!(ContainerKind::Brewing.result_slot(), None);
    }

    #[test]
    fn nothing_is_placed_in_a_result_slot_and_the_server_moves_the_rest() {
        let mut menu = OpenContainer::new(1, ContainerKind::Stonecutter, String::new());
        let mut carried = ItemStack::new(3, &Item::STONE);
        menu.click(1, 0, ClickType::Pickup, Clicker::default(), &mut carried);
        assert!(menu.slots[1].is_empty());
        assert_eq!(carried.item_count, 3);
        let mut furnace = OpenContainer::new(1, ContainerKind::Furnace, String::new());
        furnace.slots[3] = ItemStack::new(3, &Item::STONE).into();
        let click = furnace.click(3, 0, ClickType::QuickMove, Clicker::default(), &mut empty());
        assert_eq!(click.changed, [] as [i16; 0]);
        assert_eq!(furnace.slots[3].item_count, 3);
    }

    #[test]
    fn a_bundle_on_a_result_slot_only_predicts_the_sound() {
        let bundle = || {
            let mut stack = ItemStack::new(1, &Item::BUNDLE);
            stack.set_data_component(BundleContentsImpl::new(Vec::new()));
            stack
        };
        let mut menu = OpenContainer::new(1, ContainerKind::Furnace, String::new());
        menu.slots[2] = ItemStack::new(5, &Item::IRON_INGOT).into();
        let mut carried = bundle();
        let click = menu.click(2, 0, ClickType::Pickup, Clicker::default(), &mut carried);
        assert_eq!(click.sound, Some(BundleSound::Insert));
        assert_eq!(click.changed, [] as [i16; 0]);
        assert_eq!(menu.slots[2].item_count, 5);
        assert!(stacks_equal(&carried, &bundle()));
    }

    #[test]
    fn a_bundle_takes_the_anvil_result_only_when_its_cost_is_paid() {
        let mut carried = ItemStack::new(1, &Item::BUNDLE);
        carried.set_data_component(BundleContentsImpl::new(Vec::new()));
        let mut anvil = OpenContainer::new(1, ContainerKind::Anvil, String::new());
        anvil.slots[2] = ItemStack::new(1, &Item::IRON_SWORD).into();
        let sound = |anvil: &mut OpenContainer, infinite_materials, experience_level| {
            let clicker = Clicker {
                infinite_materials,
                experience_level,
            };
            let mut carried = carried.clone();
            anvil
                .click(2, 0, ClickType::Pickup, clicker, &mut carried)
                .sound
        };
        // No cost: not even creative takes it.
        assert_eq!(sound(&mut anvil, true, 30), Some(BundleSound::InsertFail));
        anvil.set_data(0, 3);
        assert_eq!(sound(&mut anvil, false, 2), Some(BundleSound::InsertFail));
        assert_eq!(sound(&mut anvil, false, 3), Some(BundleSound::Insert));
        assert_eq!(sound(&mut anvil, true, 0), Some(BundleSound::Insert));
    }

    #[test]
    fn container_data_reads_zero_until_the_server_sets_it() {
        let mut menu = OpenContainer::new(1, ContainerKind::Furnace, String::new());
        assert_eq!(menu.data(2), 0);
        menu.set_data(2, 137);
        assert_eq!((menu.data(0), menu.data(2)), (0, 137));
    }

    #[test]
    fn player_slots_round_trip() {
        let mut inventory = Inventory::default();
        inventory.slots_mut()[9] = ItemStack::new(1, &Item::STONE).into();
        inventory.slots_mut()[36] = ItemStack::new(4, &Item::DIRT).into();
        let mut menu = OpenContainer::new(1, ContainerKind::Generic { rows: 3 }, "Chest");
        menu.copy_player_from(&inventory);
        let mut other = Inventory::default();
        menu.copy_player_into(&mut other);
        assert_eq!(other.slots()[9].item.registry_key, "stone");
        assert_eq!(other.slots()[36].item_count, 4);
    }

    fn quick_move(menu: &mut OpenContainer, slot: i16) {
        let mut carried = empty();
        menu.click(
            slot,
            0,
            ClickType::QuickMove,
            Clicker::default(),
            &mut carried,
        );
    }

    #[test]
    fn a_chest_quick_moves_into_the_hotbar_from_the_right() {
        let mut menu = OpenContainer::new(1, ContainerKind::Generic { rows: 3 }, String::new());
        menu.slots[0] = ItemStack::new(5, &Item::STONE).into();
        quick_move(&mut menu, 0);
        assert!(menu.slots[0].is_empty());
        assert_eq!(menu.slots[62].item_count, 5);
        assert!(menu.slots[27].is_empty());
    }

    #[test]
    fn a_chest_tops_up_the_last_matching_stack_first() {
        let mut menu = OpenContainer::new(1, ContainerKind::Generic { rows: 3 }, String::new());
        menu.slots[0] = ItemStack::new(10, &Item::STONE).into();
        menu.slots[27] = ItemStack::new(60, &Item::STONE).into();
        menu.slots[54] = ItemStack::new(60, &Item::STONE).into();
        quick_move(&mut menu, 0);
        assert_eq!(menu.slots[54].item_count, 64);
        assert_eq!(menu.slots[27].item_count, 64);
        assert_eq!(menu.slots[62].item_count, 2);
    }

    #[test]
    fn the_player_quick_moves_into_a_chest_from_the_front() {
        let mut menu = OpenContainer::new(1, ContainerKind::Generic { rows: 3 }, String::new());
        menu.slots[60] = ItemStack::new(3, &Item::DIRT).into();
        quick_move(&mut menu, 60);
        assert_eq!(menu.slots[0].item_count, 3);
    }

    #[test]
    fn a_crafting_table_falls_back_to_the_hotbar_when_its_grid_is_full() {
        let mut menu = OpenContainer::new(1, ContainerKind::Crafting, String::new());
        for slot in &mut menu.slots[1..10] {
            *slot = ItemStack::new(1, &Item::DIRT).into();
        }
        menu.slots[10] = ItemStack::new(1, &Item::STONE).into();
        quick_move(&mut menu, 10);
        assert!(menu.slots[10].is_empty());
        assert_eq!(menu.slots[37].item_count, 1);
        quick_move(&mut menu, 37);
        assert_eq!(menu.slots[10].item_count, 1);
    }

    #[test]
    fn a_crafting_table_fills_its_grid_first() {
        let mut menu = OpenContainer::new(1, ContainerKind::Crafting, String::new());
        menu.slots[40] = ItemStack::new(2, &Item::DIRT).into();
        quick_move(&mut menu, 40);
        assert_eq!(menu.slots[1].item_count, 2);
        assert!(menu.slots[0].is_empty());
    }
}
