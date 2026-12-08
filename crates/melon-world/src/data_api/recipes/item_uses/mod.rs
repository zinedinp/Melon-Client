//! What items do outside recipes (`mod-client:recipes/item-uses`): fuels,
//! compostables, anvil and grindstone uses, as JEI's vanilla categories list
//! them, from the items' default components in `pumpkin_data`.
//!
//! Items and enchantments are the client's built-in ones: the server's
//! datapacks (changed fuels, enchantments) stay unseen.

mod anvil;
mod grindstone;

use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use miraculix::cast::Cast;
use pumpkin_data::Enchantment;
use pumpkin_data::data_component::DataComponent;
use pumpkin_data::data_component_impl::{
    CompostableImpl, CookingFuelImpl, EnchantmentsImpl, StoredEnchantmentsImpl,
};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

/// An item that burns in furnaces.
#[derive(Clone)]
pub struct Fuel {
    pub item: ItemStack,
    /// Ticks it burns in a furnace.
    pub burn_ticks: u32,
    /// How fast a furnace cooks with it.
    pub speed: f32,
    /// Ticks it burns in a blast furnace or smoker.
    pub fast_burn_ticks: u32,
    pub fast_speed: f32,
}

/// An item a composter takes.
#[derive(Clone)]
pub struct Compostable {
    pub item: ItemStack,
    /// The chance one raises the level, 0 to 1.
    pub chance: f32,
}

/// An anvil's or grindstone's inputs and result, together by index; a
/// list of one goes with every index.
#[derive(Clone)]
pub struct StationUse {
    pub id: String,
    pub left: Vec<ItemStack>,
    pub right: Vec<ItemStack>,
    pub outputs: Vec<ItemStack>,
    /// The anvil's level cost per output; empty for the grindstone.
    pub costs: Vec<u32>,
}

static FUELS: LazyLock<Arc<[Fuel]>> = LazyLock::new(|| compute_fuels().into());
static COMPOSTABLES: LazyLock<Arc<[Compostable]>> = LazyLock::new(|| compute_compostables().into());
static ANVIL: LazyLock<Arc<[StationUse]>> = LazyLock::new(|| anvil::uses().into());
static GRINDSTONE: LazyLock<Arc<[StationUse]>> = LazyLock::new(|| grindstone::uses().into());

/// Every fuel, by furnace burn time (`FuelRecipeMaker`).
#[must_use]
pub fn fuels() -> Arc<[Fuel]> {
    FUELS.clone()
}

/// Every compostable, by chance (`CompostingRecipeMaker`).
#[must_use]
pub fn compostables() -> Arc<[Compostable]> {
    COMPOSTABLES.clone()
}

/// Repairs and enchanted books on items (`AnvilRecipeMaker`).
#[must_use]
pub fn anvil() -> Arc<[StationUse]> {
    ANVIL.clone()
}

/// Repairs and disenchanting (`GrindstoneRecipeMaker`).
#[must_use]
pub fn grindstone() -> Arc<[StationUse]> {
    GRINDSTONE.clone()
}

/// Every item of the registry but air, by id.
fn items() -> impl Iterator<Item = &'static Item> {
    (1..=u16::MAX).filter_map(Item::from_id)
}

/// Every enchantment, by id (`minecraft:aqua_affinity` first).
fn enchantments() -> Vec<&'static Enchantment> {
    let mut all: Vec<_> = Enchantment::all().copied().collect();
    all.sort_by_key(|e| e.registry_key);
    all
}

/// `namespace:path` of `item`.
fn item_id(item: &Item) -> String {
    if item.registry_key.contains(':') {
        item.registry_key.to_owned()
    } else {
        format!("minecraft:{}", item.registry_key)
    }
}

/// `namespace:path` of `enchantment`.
fn enchantment_id(enchantment: &Enchantment) -> String {
    if enchantment.registry_key.contains(':') {
        enchantment.registry_key.to_owned()
    } else {
        format!("minecraft:{}", enchantment.registry_key)
    }
}

/// `ItemStack.setDamageValue(getMaxDamage() * 3 / 4)` on a new stack of `item`.
fn worn(item: &'static Item, max_damage: i32) -> ItemStack {
    let mut stack = ItemStack::new(1, item);
    stack.set_damage(max_damage * 3 / 4);
    stack
}

fn compute_fuels() -> Vec<Fuel> {
    let mut fuels: Vec<Fuel> = items()
        .filter_map(|item| {
            let stack = ItemStack::new(1, item);
            let fuel = stack.get_data_component::<CookingFuelImpl>()?;
            let burn_ticks = u32::from(fuel.get_burn_ticks(false));
            (burn_ticks > 0).then(|| Fuel {
                burn_ticks,
                speed: fuel.get_speed_multiplier(false),
                fast_burn_ticks: u32::from(fuel.get_burn_ticks(true)),
                fast_speed: fuel.get_speed_multiplier(true),
                item: stack.clone(),
            })
        })
        .collect();
    fuels.sort_by_key(|fuel| fuel.burn_ticks);
    fuels
}

fn compute_compostables() -> Vec<Compostable> {
    let mut compostables: Vec<Compostable> = items()
        .filter_map(|item| {
            let stack = ItemStack::new(1, item);
            let chance = stack.get_data_component::<CompostableImpl>()?.chance;
            (chance > 0.0).then(|| Compostable {
                item: stack.clone(),
                chance,
            })
        })
        .collect();
    compostables.sort_by(|a, b| a.chance.total_cmp(&b.chance));
    compostables
}

/// `EnchantmentHelper.getEnchantmentsForCrafting`: a book's stored ones,
/// else the stack's own.
fn enchantments_of(stack: &ItemStack) -> Vec<(&'static Enchantment, i32)> {
    let list = if stack.item.id == Item::ENCHANTED_BOOK.id {
        stack
            .get_data_component::<StoredEnchantmentsImpl>()
            .map(|e| e.enchantment.to_vec())
    } else {
        stack
            .get_data_component::<EnchantmentsImpl>()
            .map(|e| e.enchantment.to_vec())
    };
    list.unwrap_or_default()
}

/// `EnchantmentHelper.setEnchantments`; none leaves the item's default.
fn set_enchantments(stack: &mut ItemStack, enchantments: Vec<(&'static Enchantment, i32)>) {
    let book = stack.item.id == Item::ENCHANTED_BOOK.id;
    let id = if book {
        DataComponent::StoredEnchantments
    } else {
        DataComponent::Enchantments
    };
    if enchantments.is_empty() {
        stack.patch.retain(|(component, _)| *component != id);
    } else if book {
        stack.set_data_component(StoredEnchantmentsImpl {
            enchantment: Cow::Owned(enchantments),
        });
    } else {
        stack.set_data_component(EnchantmentsImpl {
            enchantment: Cow::Owned(enchantments),
        });
    }
}

/// `AnvilMenu.calculateIncreasedRepairCost`.
fn increased_repair_cost(cost: i32) -> i32 {
    (i64::from(cost) * 2 + 1).saturating_as::<i32>()
}

#[cfg(test)]
mod tests;
