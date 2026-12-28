//! Trading with a villager of the integrated server: what the client works out itself is
//! what the server does.

use super::MenuWorld;
use melon_world::inventory::{ClickType, ContainerKind, OpenContainer};
use melon_world::player::hands::Hand;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

/// Bread for 5 emeralds, three times; a diamond for a paper named Ticket, once.
const VILLAGER: &str = "summon villager ~ ~ ~3 {NoAI:1b,\
    VillagerData:{profession:\"minecraft:farmer\",level:1,type:\"minecraft:plains\"},\
    Offers:{Recipes:[\
    {buy:{id:\"minecraft:emerald\",count:5},sell:{id:\"minecraft:bread\",count:6},\
    maxUses:3,xp:2,priceMultiplier:0.0f},\
    {buy:{id:\"minecraft:paper\",count:1,components:{\"minecraft:custom_name\":\"Ticket\"}},\
    sell:{id:\"minecraft:diamond\",count:1},maxUses:1,xp:1,priceMultiplier:0.0f}]}}";

/// Every filled slot.
fn filled(menu: &OpenContainer) -> Vec<(usize, &'static str, u8)> {
    let slots = menu.slots.iter().enumerate();
    slots
        .filter(|(_, stack)| !stack.is_empty())
        .map(|(slot, stack)| (slot, stack.item.registry_key, stack.item_count))
        .collect()
}

fn uses(menu: &OpenContainer) -> Vec<i32> {
    let trades = menu.trades.as_ref().expect("the trades came");
    trades.offers.iter().map(|offer| offer.uses).collect()
}

/// The menu is as `expected` at once, and still when the server has answered.
fn agrees(w: &mut MenuWorld, expected: &[(usize, &'static str, u8)], traded: [i32; 2]) {
    assert_eq!(filled(w.menu()), expected, "here");
    assert_eq!(uses(w.menu()), traded, "here");
    std::thread::sleep(std::time::Duration::from_millis(700));
    w.pump();
    assert_eq!(filled(w.menu()), expected, "on the server");
    assert_eq!(uses(w.menu()), traded, "on the server");
}

fn select(w: &mut MenuWorld, index: usize) {
    w.menu.as_mut().expect("open").select_trade(index);
    w.world
        .session
        .send_select_trade(i32::try_from(index).expect("few trades"));
}

/// Right-clicks the villager until its trades came.
fn open(w: &mut MenuWorld, villager: i32) {
    w.world
        .session
        .send_interact(villager, Hand::Main, [0.0, 1.0, 0.0], false);
    w.wait("the trades open", |w| {
        w.menu.as_ref().is_some_and(|menu| {
            menu.kind == ContainerKind::Merchant
                && menu.trades.is_some()
                && !filled(menu).is_empty()
        })
    });
}

#[test]
#[ignore = "starts an integrated server"]
fn trades_go_as_the_client_expects() {
    let mut w = MenuWorld::open("trading", "Trader");
    w.give(0, &Item::EMERALD, 20);
    let mut ticket = ItemStack::new(1, &Item::PAPER);
    ticket.set_custom_name("Ticket".to_owned());
    w.world.session.send_creative_slot(37, &ticket);
    w.world.session.send_command(VILLAGER);
    let kind = i32::from(pumpkin_data::entity::EntityType::VILLAGER.id);
    w.wait("the villager added", |w| {
        w.added.iter().any(|&(_, added)| added == kind)
    });
    let villager = w.added.iter().find(|added| added.1 == kind).unwrap().0;
    open(&mut w, villager);
    let offers = &w.menu().trades.as_ref().unwrap().offers;
    assert_eq!(offers.len(), 2);
    assert!(offers[1].base_cost_a.has_custom_name());

    select(&mut w, 0);
    let bread = ("bread", 6);
    let paid = [(0, "emerald", 20), (2, bread.0, bread.1), (31, "paper", 1)];
    agrees(&mut w, &paid, [0, 0]);

    // Three trades at once, then it is sold out.
    w.click(2, 0, ClickType::QuickMove);
    let sold_out = [(0, "emerald", 5), (31, "paper", 1), (38, "bread", 18)];
    agrees(&mut w, &sold_out, [3, 0]);
    assert_eq!(w.menu().trades.as_ref().unwrap().xp, 6);

    // The emeralds go back, the named paper is the price.
    select(&mut w, 1);
    let ticket = [
        (0, "paper", 1),
        (2, "diamond", 1),
        (37, "emerald", 5),
        (38, "bread", 18),
    ];
    agrees(&mut w, &ticket, [3, 0]);
    // Onto hotbar slot 0 by its key.
    w.click(2, 0, ClickType::Swap);
    let done = [(30, "diamond", 1), (37, "emerald", 5), (38, "bread", 18)];
    agrees(&mut w, &done, [3, 1]);

    // Opened again, the server tells everything anew.
    w.close();
    open(&mut w, villager);
    assert_eq!(filled(w.menu()), done);
    assert_eq!(uses(w.menu()), [3, 1]);
}
