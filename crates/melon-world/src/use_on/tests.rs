use glam::DVec3;
use pumpkin_data::Block;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use super::*;

/// The state of `block` with all of `props` (`key`, `value`).
fn state(block: &Block, props: &[(&str, &str)]) -> u16 {
    block
        .states
        .iter()
        .find(|s| {
            let all = block.properties(s.id).map_or_default(|p| p.to_props());
            props
                .iter()
                .all(|(k, v)| all.iter().any(|q| q.key_str() == *k && q.value_str() == *v))
        })
        .map(|s| s.id.as_u16())
        .expect("state")
}

fn stack(item: &'static Item) -> ItemStack {
    ItemStack::new(1, item)
}

/// A main-hand click on the top of `state`'s middle, the off hand empty.
fn click(state: u16, held: &ItemStack) -> Click<'_> {
    Click {
        state,
        face: Dir::Up,
        at: DVec3::new(0.5, 1.0, 0.5),
        above_air: true,
        main_hand: true,
        hands: [held, ItemStack::EMPTY],
        waxed: false,
        player: Player::NONE
            .with(Ability::MayBuild, true)
            .with(Ability::CanEat, true),
    }
}

fn taken(swing: bool) -> BlockStep {
    BlockStep::Taken {
        swing,
        without_item: false,
    }
}

#[test]
fn a_statue_takes_any_click_but_an_axe_and_honeycomb_wax() {
    let statue = state(&Block::COPPER_GOLEM_STATUE, &[]);
    let waxed = state(&Block::WAXED_OXIDIZED_COPPER_GOLEM_STATUE, &[]);
    let dirt = stack(&Item::DIRT);
    let empty = ItemStack::EMPTY;
    for held in [&dirt, empty] {
        assert_eq!(
            block_steps(&click(statue, held)),
            taken(true),
            "{}",
            held.item.registry_key
        );
    }
    // An unweathered statue's axe wakes the golem; a waxed one's is scraped by the axe.
    let axe = stack(&Item::IRON_AXE);
    assert_eq!(block_steps(&click(statue, &axe)), taken(true));
    assert_eq!(block_steps(&click(waxed, &axe)), BlockStep::Item);
    assert_eq!(use_on(&click(waxed, &axe)), Reply::SUCCESS);
    // Honeycomb waxes the unwaxed one and turns the waxed one's pose.
    let comb = stack(&Item::HONEYCOMB);
    assert_eq!(block_steps(&click(statue, &comb)), BlockStep::Item);
    assert_eq!(use_on(&click(statue, &comb)), Reply::SUCCESS);
    assert_eq!(block_steps(&click(waxed, &comb)), taken(true));
}

#[test]
fn an_ender_eye_swings_into_an_empty_frame_only() {
    let eye = stack(&Item::ENDER_EYE);
    let empty = state(&Block::END_PORTAL_FRAME, &[("eye", "false")]);
    let full = state(&Block::END_PORTAL_FRAME, &[("eye", "true")]);
    assert_eq!(block_steps(&click(empty, &eye)), BlockStep::Item);
    assert_eq!(use_on(&click(empty, &eye)), Reply::SUCCESS);
    assert_eq!(use_on(&click(full, &eye)), Reply::Pass);
}

#[test]
fn blocks_that_take_a_held_block_leave_no_ghost() {
    let glowstone = stack(&Item::GLOWSTONE);
    let anchor = |charges| state(&Block::RESPAWN_ANCHOR, &[("charges", charges)]);
    assert_eq!(block_steps(&click(anchor("0"), &glowstone)), taken(true));
    // Full, it would set the spawn: still no glowstone placed.
    assert_eq!(
        block_steps(&click(anchor("4"), &glowstone)),
        BlockStep::Taken {
            swing: false,
            without_item: true
        }
    );
    let cobble = stack(&Item::COBBLESTONE);
    assert_eq!(block_steps(&click(anchor("0"), &cobble)), BlockStep::Item);

    let dirt = stack(&Item::DIRT);
    let pot = state(&Block::DECORATED_POT, &[]);
    assert_eq!(block_steps(&click(pot, &dirt)), taken(true));
    let sign = state(&Block::OAK_SIGN, &[]);
    assert_eq!(block_steps(&click(sign, &dirt)), taken(false));
    let waxed = Click {
        waxed: true,
        ..click(sign, &dirt)
    };
    assert_eq!(block_steps(&waxed), taken(true));
    let flower_pot = state(&Block::FLOWER_POT, &[]);
    let poppy = stack(&Item::POPPY);
    assert_eq!(block_steps(&click(flower_pot, &poppy)), taken(true));
    // An empty pot takes anything else without a swing.
    assert!(matches!(
        block_steps(&click(flower_pot, &dirt)),
        BlockStep::Taken { swing: false, .. }
    ));
    let composter = state(&Block::COMPOSTER, &[("level", "0")]);
    let leaves = stack(&Item::OAK_LEAVES);
    assert_eq!(block_steps(&click(composter, &leaves)), taken(true));
    assert_eq!(block_steps(&click(composter, &dirt)), BlockStep::Item);
    let cake = state(&Block::CAKE, &[("bites", "0")]);
    let candle = stack(&Item::CANDLE);
    assert_eq!(block_steps(&click(cake, &candle)), taken(true));

    let stone = state(&Block::STONE, &[]);
    assert_eq!(block_steps(&click(stone, &dirt)), BlockStep::Item);
}

#[test]
fn doors_chests_and_levers_are_used_by_the_main_hand_alone() {
    let empty = ItemStack::EMPTY;
    for block in [
        &Block::CHEST,
        &Block::OXIDIZED_COPPER_CHEST,
        &Block::OAK_DOOR,
        &Block::LEVER,
        &Block::CRAFTER,
    ] {
        let used = block_steps(&click(state(block, &[]), empty));
        assert_eq!(
            used,
            BlockStep::Taken {
                swing: true,
                without_item: true
            },
            "{}",
            block.name
        );
    }
    let iron = state(&Block::IRON_DOOR, &[]);
    assert_eq!(block_steps(&click(iron, empty)), BlockStep::Item);
    let mut off = click(state(&Block::OAK_DOOR, &[]), empty);
    off.main_hand = false;
    assert_eq!(block_steps(&off), BlockStep::Item);
}

#[test]
fn a_bell_rings_from_its_sides_below_the_top() {
    let empty = ItemStack::EMPTY;
    let bell = state(
        &Block::BELL,
        &[("attachment", "floor"), ("facing", "north")],
    );
    let side = |face: Dir, y: f64| Click {
        face,
        at: DVec3::new(0.5, y, 0.5),
        ..click(bell, empty)
    };
    assert_eq!(use_without_item(&side(Dir::North, 0.5)), Reply::SUCCESS);
    assert_eq!(use_without_item(&side(Dir::East, 0.5)), Reply::Pass);
    assert_eq!(use_without_item(&side(Dir::North, 0.9)), Reply::Pass);
}

#[test]
fn a_shelf_takes_an_item_on_its_front_only() {
    let shelf = state(&Block::OAK_SHELF, &[("facing", "north")]);
    let dirt = stack(&Item::DIRT);
    let at = |face: Dir, x: f64| Click {
        face,
        at: DVec3::new(x, 0.5, 0.0),
        ..click(shelf, &dirt)
    };
    assert_eq!(at(Dir::North, 0.1).hit_slot(1, 3), Some(2));
    assert_eq!(at(Dir::North, 0.9).hit_slot(1, 3), Some(0));
    assert_eq!(use_item_on(&at(Dir::North, 0.5)), Reply::CONSUME);
    assert_eq!(use_item_on(&at(Dir::Up, 0.5)), Reply::Pass);
}

#[test]
fn items_act_on_the_blocks_they_change() {
    let on = |item: &'static Item, block: &Block| {
        let held = stack(item);
        use_on(&click(state(block, &[]), &held))
    };
    assert_eq!(on(&Item::DIAMOND_PICKAXE, &Block::STONE), Reply::Pass);
    assert_eq!(on(&Item::DIAMOND_AXE, &Block::STONE), Reply::Pass);
    assert_eq!(on(&Item::DIAMOND_AXE, &Block::OAK_LOG), Reply::SUCCESS);
    assert_eq!(
        on(&Item::DIAMOND_AXE, &Block::STRIPPED_OAK_LOG),
        Reply::Pass
    );
    assert_eq!(on(&Item::IRON_SHOVEL, &Block::GRASS_BLOCK), Reply::SUCCESS);
    assert_eq!(on(&Item::BONE_MEAL, &Block::OAK_SAPLING), Reply::SUCCESS);
    assert_eq!(on(&Item::BONE_MEAL, &Block::STONE), Reply::Pass);
    assert_eq!(on(&Item::HONEYCOMB, &Block::COPPER_BLOCK), Reply::SUCCESS);
    assert_eq!(
        on(&Item::HONEYCOMB, &Block::WAXED_COPPER_BLOCK),
        Reply::Pass
    );
    assert_eq!(on(&Item::COMPASS, &Block::LODESTONE), Reply::SUCCESS);
    assert_eq!(on(&Item::MINECART, &Block::RAIL), Reply::SUCCESS);
    assert_eq!(on(&Item::MINECART, &Block::STONE), Reply::Fail);

    let held = stack(&Item::IRON_SHOVEL);
    let covered = Click {
        above_air: false,
        ..click(state(&Block::GRASS_BLOCK, &[]), &held)
    };
    assert_eq!(use_on(&covered), Reply::Pass);
}

/// `BlockTransformer`'s shovel and hoe sounds: not from below, air above
/// (but rooted dirt), and not with a shield's guard up.
#[test]
fn shovels_and_hoes_sound_only_where_they_transform() {
    let sound = |item: &'static Item, block: &Block, edit: fn(&mut Click<'_>)| {
        let held = stack(item);
        let mut c = click(state(block, &[]), &held);
        edit(&mut c);
        use_on_sound(&c, false)
    };
    let shovel = &Item::IRON_SHOVEL;
    let hoe = &Item::IRON_HOE;
    assert_eq!(
        sound(shovel, &Block::GRASS_BLOCK, |_| {}),
        Some("item.shovel.flatten")
    );
    assert_eq!(
        sound(shovel, &Block::GRASS_BLOCK, |c| c.face = Dir::Down),
        None
    );
    assert_eq!(
        sound(shovel, &Block::GRASS_BLOCK, |c| c.above_air = false),
        None
    );
    assert_eq!(sound(shovel, &Block::STONE, |_| {}), None);
    assert_eq!(sound(hoe, &Block::DIRT, |_| {}), Some("item.hoe.till"));
    assert_eq!(
        sound(hoe, &Block::COARSE_DIRT, |c| c.face = Dir::Down),
        None
    );
    assert_eq!(
        sound(hoe, &Block::ROOTED_DIRT, |c| {
            c.face = Dir::Down;
            c.above_air = false;
        }),
        Some("item.hoe.till")
    );
    assert_eq!(sound(hoe, &Block::DIRT, |c| c.player = Player::NONE), None);
    let shield = stack(&Item::SHIELD);
    let held = stack(hoe);
    let guarded = Click {
        hands: [&held, &shield],
        ..click(state(&Block::DIRT, &[]), &held)
    };
    assert_eq!(use_on_sound(&guarded, false), None);
    assert_eq!(use_on_sound(&guarded, true), Some("item.hoe.till"));
    let kelp = state(&Block::KELP, &[("age", "3")]);
    let shears = stack(&Item::SHEARS);
    assert_eq!(
        use_on_sound(&click(kelp, &shears), false),
        Some("block.growing_plant.crop")
    );
}
