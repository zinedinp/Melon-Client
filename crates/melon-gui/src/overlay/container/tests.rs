use super::*;
use melon_world::inventory::MountLook;

const LOOK: MountLook = MountLook {
    entity: 1,
    saddle: true,
    armor: true,
    nautilus: false,
};

const KINDS: [ContainerKind; 25] = [
    ContainerKind::Generic { rows: 1 },
    ContainerKind::Generic { rows: 2 },
    ContainerKind::Generic { rows: 3 },
    ContainerKind::Generic { rows: 4 },
    ContainerKind::Generic { rows: 5 },
    ContainerKind::Generic { rows: 6 },
    ContainerKind::Hopper,
    ContainerKind::Dispenser,
    ContainerKind::Crafting,
    ContainerKind::Furnace,
    ContainerKind::BlastFurnace,
    ContainerKind::Smoker,
    ContainerKind::Anvil,
    ContainerKind::Grindstone,
    ContainerKind::Smithing,
    ContainerKind::Cartography,
    ContainerKind::Loom,
    ContainerKind::Stonecutter,
    ContainerKind::Brewing,
    ContainerKind::Beacon,
    ContainerKind::Enchantment,
    ContainerKind::Merchant,
    ContainerKind::Mount {
        columns: 0,
        look: LOOK,
    },
    ContainerKind::Mount {
        columns: 5,
        look: LOOK,
    },
    ContainerKind::Unsupported,
];

#[test]
fn every_menu_has_a_slot_for_each_of_its_items() {
    for kind in KINDS {
        assert_eq!(menu_layout(kind).len(), kind.slot_count(), "{kind:?}");
    }
}

#[test]
fn no_slot_reaches_past_its_panel() {
    for kind in KINDS {
        assert_eq!(
            menu_layout(kind).slots_outside_panel(),
            Vec::<usize>::new(),
            "{kind:?}"
        );
    }
}

#[test]
fn every_slot_has_its_vanilla_section() {
    for kind in KINDS {
        let layout = menu_layout(kind);
        for slot in 0..layout.len() {
            assert_ne!(
                layout.group(slot),
                Some(&crate::nav::GroupHint::Auto),
                "{kind:?} {slot}"
            );
        }
    }
}

#[test]
fn tab_walks_a_furnace_in_vanilla_order() {
    use crate::nav::KeyNav;
    use crate::overlay::OverlayNode::Slot;
    let layout = menu_layout(ContainerKind::Furnace);
    let mut nav = KeyNav::default();
    nav.rebuild(overlay::menu_nodes(&layout, layout.len(), Vec::new()));
    let tab = InputBind::new("key.keyboard.tab");
    let order: Vec<_> = (0..6)
        .map(|_| {
            nav.key(&tab, false, false);
            nav.focused()
        })
        .collect();
    // Input, fuel, result, the inventory, the hotbar, and round again.
    assert_eq!(order, [0, 1, 2, 3, 30, 0].map(|slot| Some(Slot(slot))));
}

#[test]
fn the_player_inventory_sits_where_vanilla_adds_it() {
    let main_y = |kind: ContainerKind| {
        let layout = menu_layout(kind);
        let first = kind.container_slots();
        let (_, main) = layout.slot_position(first).unwrap();
        let (_, hotbar) = layout.slot_position(first + 27).unwrap();
        assert_eq!(hotbar, main + 58.0, "{kind:?}");
        main
    };
    assert_eq!(main_y(ContainerKind::Generic { rows: 3 }), 85.0);
    assert_eq!(main_y(ContainerKind::Generic { rows: 6 }), 139.0);
    assert_eq!(main_y(ContainerKind::Hopper), 51.0);
    assert_eq!(main_y(ContainerKind::Dispenser), 84.0);
    assert_eq!(main_y(ContainerKind::Crafting), 84.0);
    for kind in [
        ContainerKind::Furnace,
        ContainerKind::Anvil,
        ContainerKind::Grindstone,
        ContainerKind::Smithing,
        ContainerKind::Cartography,
        ContainerKind::Loom,
        ContainerKind::Stonecutter,
        ContainerKind::Brewing,
        ContainerKind::Enchantment,
    ] {
        assert_eq!(main_y(kind), 84.0, "{kind:?}");
    }
    assert_eq!(main_y(ContainerKind::Beacon), 137.0);
    assert_eq!(main_y(ContainerKind::Merchant), 84.0);
}
