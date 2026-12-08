//! `AnvilRecipeMaker`: repairs with a second item and with materials, and
//! enchanted books on items; results and costs from `AnvilMenu.createResult`
//! for a survival player without renaming.

use std::borrow::Cow;

use pumpkin_data::Enchantment;
use pumpkin_data::data_component::DataComponent;
use pumpkin_data::data_component_impl::{
    EnchantableImpl, IDSet, RepairableImpl, StoredEnchantmentsImpl,
};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, Taggable, get_tag_ids};

use super::{
    StationUse, enchantment_id, enchantments, enchantments_of, increased_repair_cost, item_id,
    items, set_enchantments, worn,
};

/// `AnvilMenu`'s "Too Expensive!" from this cost on.
const TOO_EXPENSIVE: i64 = 40;

pub(super) fn uses() -> Vec<StationUse> {
    let mut uses = repairs();
    uses.extend(books());
    uses
}

/// `getRepairRecipes`: every damageable item with itself and with its materials.
fn repairs() -> Vec<StationUse> {
    let mut uses = Vec::new();
    for item in items() {
        let stack = ItemStack::new(1, item);
        let Some(max) = stack.get_max_damage().filter(|_| stack.is_damageable()) else {
            continue;
        };
        let id = item_id(item);
        let worn = worn(item, max);
        if let Some((output, cost)) = create_result(&worn, &worn) {
            uses.push(StationUse {
                id: format!("self-repair/{id}"),
                left: vec![worn.clone()],
                right: vec![worn],
                outputs: vec![output],
                costs: vec![cost],
            });
        }
        let mut broken = stack.clone();
        broken.set_damage(max);
        let (right, results): (Vec<_>, Vec<_>) = repair_materials(&stack)
            .into_iter()
            .filter_map(|material| {
                create_result(&broken, &material).map(|result| (material, result))
            })
            .unzip();
        // Every material repairs alike: one result stands for all.
        if let Some((output, cost)) = results.into_iter().next() {
            uses.push(StationUse {
                id: format!("materials-repair/{id}"),
                left: vec![broken],
                right,
                outputs: vec![output],
                costs: vec![cost],
            });
        }
    }
    uses
}

/// `Repairable.items()` of `stack`, one of each.
fn repair_materials(stack: &ItemStack) -> Vec<ItemStack> {
    let Some(repairable) = stack.get_data_component::<RepairableImpl>() else {
        return Vec::new();
    };
    match &repairable.items {
        IDSet::Tag(tag) => {
            let tag = tag.strip_prefix('#').unwrap_or(tag);
            let tag = if tag.contains(':') {
                tag.to_owned()
            } else {
                format!("minecraft:{tag}")
            };
            get_tag_ids(RegistryKey::Item, &tag)
                .into_iter()
                .flatten()
                .filter_map(|&id| Item::from_id(id))
                .map(|item| ItemStack::new(1, item))
                .collect()
        }
        IDSet::IDs(items) => items.iter().map(|item| ItemStack::new(1, item)).collect(),
    }
}

/// `getBookEnchantmentRecipes`: each enchantable item with the books of every
/// enchantment it takes, a level per index.
fn books() -> Vec<StationUse> {
    let enchantments = enchantments();
    let mut uses = Vec::new();
    for item in items() {
        let stack = ItemStack::new(1, item);
        if stack.get_data_component::<EnchantableImpl>().is_none() {
            continue;
        }
        for &enchantment in &enchantments {
            if !item.has_tag(enchantment.supported_items) {
                continue;
            }
            let (right, results): (Vec<_>, Vec<_>) = (1..=enchantment.max_level)
                .map(|level| book(enchantment, level))
                .filter_map(|book| create_result(&stack, &book).map(|result| (book, result)))
                .unzip();
            if results.is_empty() {
                continue;
            }
            let (outputs, costs) = results.into_iter().unzip();
            uses.push(StationUse {
                id: format!("book/{}/{}", item_id(item), enchantment_id(enchantment)),
                left: vec![stack.clone()],
                right,
                outputs,
                costs,
            });
        }
    }
    uses
}

/// An enchanted book holding `enchantment` at `level`.
pub(super) fn book(enchantment: &'static Enchantment, level: i32) -> ItemStack {
    let mut book = ItemStack::new(1, &Item::ENCHANTED_BOOK);
    book.set_data_component(StoredEnchantmentsImpl {
        enchantment: Cow::Owned(vec![(enchantment, level)]),
    });
    book
}

/// `Enchantment.areCompatible`.
fn compatible(a: &Enchantment, b: &Enchantment) -> bool {
    a.id != b.id
        && !a.exclusive_set.is_some_and(|set| b.has_tag(set))
        && !b.exclusive_set.is_some_and(|set| a.has_tag(set))
}

/// `AnvilMenu.createResult` without renaming, for a survival player: the
/// result and its cost in levels; `None` where the anvil shows nothing.
pub(super) fn create_result(input: &ItemStack, addition: &ItemStack) -> Option<(ItemStack, u32)> {
    if input.is_empty() {
        return None;
    }
    let mut result = input.clone();
    let mut enchantments = enchantments_of(&result);
    let tax = i64::from(input.get_repair_cost()) + i64::from(addition.get_repair_cost());
    let mut price: i64 = 0;
    if !addition.is_empty() {
        let using_book = addition.has_data_component(DataComponent::StoredEnchantments);
        let max = result.get_max_damage().unwrap_or(0);
        if result.is_damageable() && input.is_valid_repair_item(addition) {
            let mut repair = result.get_damage().min(max / 4);
            if repair <= 0 {
                return None;
            }
            let mut count = 0;
            while repair > 0 && count < addition.item_count {
                result.set_damage(result.get_damage() - repair);
                price += 1;
                repair = result.get_damage().min(max / 4);
                count += 1;
            }
        } else {
            if !using_book && (result.item.id != addition.item.id || !result.is_damageable()) {
                return None;
            }
            if result.is_damageable() && !using_book {
                let remaining1 = input.get_max_damage().unwrap_or(0) - input.get_damage();
                let remaining2 = addition.get_max_damage().unwrap_or(0) - addition.get_damage();
                let remaining = remaining1 + remaining2 + max * 12 / 100;
                let damage = (max - remaining).max(0);
                if damage < result.get_damage() {
                    result.set_damage(damage);
                    price += 2;
                }
            }
            let (mut any_compatible, mut any_incompatible) = (false, false);
            for (enchantment, level) in enchantments_of(addition) {
                let current = level_of(&enchantments, enchantment);
                let mut level = if current == level {
                    level + 1
                } else {
                    level.max(current)
                };
                let mut fits = input.item.has_tag(enchantment.supported_items)
                    || input.item.id == Item::ENCHANTED_BOOK.id;
                for &(other, _) in &enchantments {
                    if other.id != enchantment.id && !compatible(enchantment, other) {
                        fits = false;
                        price += 1;
                    }
                }
                if !fits {
                    any_incompatible = true;
                    continue;
                }
                any_compatible = true;
                level = level.min(enchantment.max_level);
                match enchantments
                    .iter_mut()
                    .find(|(e, _)| e.id == enchantment.id)
                {
                    Some(entry) => entry.1 = level,
                    None => enchantments.push((enchantment, level)),
                }
                let fee = i64::from(enchantment.anvil_cost);
                let fee = if using_book { (fee / 2).max(1) } else { fee };
                price += fee * i64::from(level);
                if input.item_count > 1 {
                    price = TOO_EXPENSIVE;
                }
            }
            if any_incompatible && !any_compatible {
                return None;
            }
        }
    }
    if price <= 0 {
        return None;
    }
    let cost = (tax + price).clamp(0, i64::from(i32::MAX));
    if cost >= TOO_EXPENSIVE {
        return None;
    }
    let base = result.get_repair_cost().max(addition.get_repair_cost());
    result.set_repair_cost(increased_repair_cost(base));
    set_enchantments(&mut result, enchantments);
    Some((result, u32::try_from(cost).ok()?))
}

fn level_of(enchantments: &[(&'static Enchantment, i32)], enchantment: &Enchantment) -> i32 {
    enchantments
        .iter()
        .find(|(e, _)| e.id == enchantment.id)
        .map_or(0, |&(_, level)| level)
}
