use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use super::{StationUse, anvil, compostables, enchantments_of, fuels, grindstone};

/// The enchantments of `stack` by id and level.
fn levels(stack: &ItemStack) -> Vec<(&'static str, i32)> {
    enchantments_of(stack)
        .into_iter()
        .map(|(e, level)| (e.registry_key, level))
        .collect()
}

fn find<'a>(uses: &'a [StationUse], id: &str) -> &'a StationUse {
    uses.iter()
        .find(|u| u.id == id)
        .unwrap_or_else(|| panic!("no use {id}"))
}

#[test]
fn coal_burns_half_as_long_and_twice_as_fast_in_a_blast_furnace() {
    let fuels = fuels();
    let coal = fuels
        .iter()
        .find(|f| f.item.item.id == Item::COAL.id)
        .expect("coal");
    assert_eq!((coal.burn_ticks, coal.fast_burn_ticks), (1600, 800));
    assert_eq!((coal.speed, coal.fast_speed), (1.0, 2.0));
    assert!(fuels.windows(2).all(|w| w[0].burn_ticks <= w[1].burn_ticks));
    assert!(!fuels.iter().any(|f| f.item.item.id == Item::STONE.id));
}

#[test]
fn compostables_carry_the_composter_chance() {
    let all = compostables();
    let chance = |item: &Item| {
        all.iter()
            .find(|c| c.item.item.id == item.id)
            .map(|c| c.chance)
    };
    assert_eq!(chance(&Item::WHEAT_SEEDS), Some(0.3));
    assert_eq!(chance(&Item::PUMPKIN_PIE), Some(1.0));
    assert_eq!(chance(&Item::STONE), None);
    assert!(all.windows(2).all(|w| w[0].chance <= w[1].chance));
}

#[test]
fn the_anvil_repairs_as_its_menu_does() {
    let uses = anvil();
    // 250 durability: two at 187 damage give 63 + 63 + 30 back, 94 left.
    let same = find(&uses, "self-repair/minecraft:iron_sword");
    assert_eq!(same.left[0].get_damage(), 187);
    assert_eq!(same.outputs[0].get_damage(), 94);
    assert_eq!(same.outputs[0].get_repair_cost(), 1);
    assert_eq!(same.costs, [2]);
    // An iron ingot mends a quarter of a broken sword.
    let material = find(&uses, "materials-repair/minecraft:iron_sword");
    assert_eq!(material.left[0].get_damage(), 250);
    assert!(
        material
            .right
            .iter()
            .any(|s| s.item.id == Item::IRON_INGOT.id)
    );
    assert_eq!(material.outputs[0].get_damage(), 188);
    assert_eq!(material.costs, [1]);
}

#[test]
fn books_enchant_items_level_by_level() {
    let uses = anvil();
    let sharpness = find(&uses, "book/minecraft:diamond_sword/minecraft:sharpness");
    assert_eq!(sharpness.right.len(), 5);
    assert_eq!(sharpness.outputs.len(), 5);
    // Sharpness costs 1 a level, halved for books but at least 1.
    assert_eq!(sharpness.costs, [1, 2, 3, 4, 5]);
    let top = &sharpness.outputs[4];
    assert_eq!(levels(top), [("sharpness", 5)]);
    assert_eq!(top.get_repair_cost(), 1);
    assert!(
        !uses
            .iter()
            .any(|u| u.id == "book/minecraft:diamond_sword/minecraft:efficiency")
    );
}

#[test]
fn the_grindstone_repairs_and_takes_enchantments_off() {
    let uses = grindstone();
    // 63 + 63 + 12 back of 250: 112 damage left.
    let same = find(&uses, "self-repair/minecraft:iron_sword");
    assert_eq!(same.outputs[0].get_damage(), 112);
    assert_eq!(same.costs, [] as [u32; 0]);
    let off = find(&uses, "disenchant/minecraft:sharpness/2");
    let sword = off
        .left
        .iter()
        .position(|s| s.item.id == Item::DIAMOND_SWORD.id)
        .expect("a sharp sword");
    assert_eq!(levels(&off.left[sword]), [("sharpness", 2)]);
    let plain = &off.outputs[sword];
    assert_eq!(plain.item.id, Item::DIAMOND_SWORD.id);
    assert!(plain.patch.is_empty(), "nothing but the plain sword");
    assert_eq!(off.right.len(), 0, "nothing on the right");
    assert!(
        !uses
            .iter()
            .any(|u| u.id.starts_with("disenchant/minecraft:binding_curse"))
    );
    assert!(ItemStack::new(1, &Item::DIAMOND_SWORD).patch.is_empty());
}
