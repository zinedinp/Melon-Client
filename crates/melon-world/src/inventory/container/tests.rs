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
