//! `GrindstoneRecipeMaker`: damageable items repaired with themselves, and
//! enchantments taken off; results from `GrindstoneMenu.computeResult`.

use pumpkin_data::Enchantment;
use pumpkin_data::data_component_impl::{EnchantableImpl, MaxDamageImpl};
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::Taggable;

use super::{
    StationUse, enchantment_id, enchantments, enchantments_of, increased_repair_cost, item_id,
    items, set_enchantments, worn,
};

/// `Math.min(enchantment.getMaxLevel(), 10)` in `getDisenchantRecipes`.
const MAX_LEVEL: i32 = 10;

pub(super) fn uses() -> Vec<StationUse> {
    let mut uses = repairs();
    uses.extend(disenchants());
    uses
}

/// `getRepairRecipes`: two worn stacks of a damageable item.
fn repairs() -> Vec<StationUse> {
    items()
        .filter_map(|item| {
            let stack = ItemStack::new(1, item);
            let max = stack.get_max_damage().filter(|_| stack.is_damageable())?;
            let worn = worn(item, max);
            let output = compute_result(&worn, &worn)?;
            Some(StationUse {
                id: format!("self-repair/{}", item_id(item)),
                left: vec![worn.clone()],
                right: vec![worn],
                outputs: vec![output],
                costs: Vec::new(),
            })
        })
        .collect()
}

/// `getDisenchantRecipes`: each enchantment but curses at each level, on
/// every enchantable item it supports.
fn disenchants() -> Vec<StationUse> {
    let enchantable: Vec<&'static Item> = items()
        .filter(|&item| {
            ItemStack::new(1, item)
                .get_data_component::<EnchantableImpl>()
                .is_some()
        })
        .collect();
    let mut uses = Vec::new();
    for enchantment in enchantments() {
        if is_curse(enchantment) {
            continue;
        }
        let supported: Vec<_> = enchantable
            .iter()
            .copied()
            .filter(|item| item.has_tag(enchantment.supported_items))
            .collect();
        for level in 1..=enchantment.max_level.min(MAX_LEVEL) {
            let (left, outputs): (Vec<_>, Vec<_>) = supported
                .iter()
                .filter_map(|&item| {
                    let mut stack = ItemStack::new(1, item);
                    stack.add_enchantment(enchantment, u16::try_from(level).ok()?);
                    let output = compute_result(&stack, ItemStack::EMPTY)?;
                    Some((stack, output))
                })
                .unzip();
            if left.is_empty() {
                continue;
            }
            uses.push(StationUse {
                id: format!("disenchant/{}/{level}", enchantment_id(enchantment)),
                left,
                right: Vec::new(),
                outputs,
                costs: Vec::new(),
            });
        }
    }
    uses
}

fn is_curse(enchantment: &Enchantment) -> bool {
    enchantment.has_tag(&pumpkin_data::tag::Enchantment::MINECRAFT_CURSE)
}

/// `GrindstoneMenu.computeResult`.
pub(super) fn compute_result(input: &ItemStack, additional: &ItemStack) -> Option<ItemStack> {
    if input.item_count > 1 || additional.item_count > 1 {
        return None;
    }
    match (input.is_empty(), additional.is_empty()) {
        (true, true) => None,
        (false, false) => merge_items(input, additional),
        (false, true) | (true, false) => {
            let item = if input.is_empty() { additional } else { input };
            (!enchantments_of(item).is_empty()).then(|| remove_non_curses(item.clone()))
        }
    }
}

/// `GrindstoneMenu.mergeItems`.
fn merge_items(input: &ItemStack, additional: &ItemStack) -> Option<ItemStack> {
    if input.item.id != additional.item.id {
        return None;
    }
    let max = |stack: &ItemStack| stack.get_max_damage().unwrap_or(0);
    let durability = max(input).max(max(additional));
    let remaining = (max(input) - input.get_damage())
        + (max(additional) - additional.get_damage())
        + durability * 5 / 100;
    let mut count = 1;
    if !input.is_damageable() {
        let matches = input.item_count == additional.item_count
            && input.are_items_and_components_equal(additional);
        if input.get_max_stack_size() < 2 || !matches {
            return None;
        }
        count = 2;
    }
    let mut merged = input.copy_with_count(count);
    if merged.is_damageable() {
        merged.set_data_component(MaxDamageImpl {
            max_damage: durability,
        });
        merged.set_damage((durability - remaining).max(0));
    }
    // `mergeEnchantsFrom`: `upgrade` keeps the higher level; a curse only where missing.
    let mut enchantments = enchantments_of(&merged);
    for (enchantment, level) in enchantments_of(additional) {
        match enchantments
            .iter_mut()
            .find(|(e, _)| e.id == enchantment.id)
        {
            Some(entry) if !is_curse(enchantment) => entry.1 = entry.1.max(level),
            Some(_) => {}
            None => enchantments.push((enchantment, level)),
        }
    }
    set_enchantments(&mut merged, enchantments);
    Some(remove_non_curses(merged))
}

/// `GrindstoneMenu.removeNonCursesFrom`.
fn remove_non_curses(mut item: ItemStack) -> ItemStack {
    let curses: Vec<_> = enchantments_of(&item)
        .into_iter()
        .filter(|(enchantment, _)| is_curse(enchantment))
        .collect();
    let repair_cost = curses.iter().fold(0, |cost, _| increased_repair_cost(cost));
    let empty = curses.is_empty();
    set_enchantments(&mut item, curses);
    if empty && item.item.id == Item::ENCHANTED_BOOK.id {
        item = item.transmute_copy(&Item::BOOK, item.item_count);
    }
    item.set_repair_cost(repair_cost);
    item
}
