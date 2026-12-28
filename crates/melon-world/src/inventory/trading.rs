//! `MerchantMenu`: picking a trade, paying for it and taking its result, run here as the
//! server will, so that the slots, the stock and the experience don't wait for it (a
//! vanilla server never sends the last two back).

use pumpkin_data::item_stack::ItemStack;

use super::bundle::{self, BundleSound};
use super::merchant::{self, Offers, Payment};
use super::{ContainerKind, KeyedStack, OpenContainer, empty, shrink, stacks_equal};

/// `RESULT_SLOT`; the payment slots are the two before it.
const RESULT: usize = 2;
/// The player's inventory, then the hotbar.
const MAIN: std::ops::Range<usize> = 3..30;
const HOTBAR: std::ops::Range<usize> = 30..39;
const PLAYER: std::ops::Range<usize> = MAIN.start..HOTBAR.end;

impl OpenContainer {
    /// `MerchantMenu.setOffers`, and the rest of the packet.
    pub fn set_offers(&mut self, offers: Offers) {
        self.trades = Some(offers);
        self.match_payment();
    }

    /// Every stack the menu shows, in its slots or in its trades, for baking their icons.
    pub fn shown_stacks(&self) -> impl Iterator<Item = &KeyedStack> {
        let trades = self.trades.iter().flat_map(Offers::stacks);
        self.slots
            .iter()
            .chain(trades)
            .filter(|stack| !stack.is_empty())
    }

    /// `MerchantMenu.getFutureTraderXp`: what taking the result gives the trader.
    #[must_use]
    pub fn future_trader_xp(&self) -> i32 {
        self.payment.future_xp
    }

    /// `MerchantScreen.selectTrade` up to the packet: `setSelectionHint`, `tryMoveItems`.
    pub fn select_trade(&mut self, index: usize) {
        if self.kind != ContainerKind::Merchant {
            return;
        }
        self.payment.hint = index;
        self.move_payment(index);
        self.payment_changed();
    }

    /// `tryMoveItems`: what was paid goes back, and what trade `index` costs comes in.
    fn move_payment(&mut self, index: usize) {
        let Some(offer) = self.trades.as_ref().and_then(|t| t.offers.get(index)) else {
            return;
        };
        let costs = [offer.base_cost_a.clone(), offer.cost_b.clone()];
        for slot in 0..costs.len() {
            if self.slots[slot].is_empty() {
                continue;
            }
            let mut back = self.slots[slot].take();
            let moved = self.move_into(&mut back, PLAYER, true);
            self.slots[slot] = back.into();
            if !moved {
                return;
            }
        }
        if !self.slots[0].is_empty() || !self.slots[1].is_empty() {
            return;
        }
        for (slot, cost) in costs.iter().enumerate() {
            if !cost.is_empty() {
                self.fill_payment(slot, cost);
            }
        }
    }

    /// `moveFromInventoryToPaymentSlot`: up to a full stack of what `cost` takes.
    fn fill_payment(&mut self, slot: usize, cost: &ItemStack) {
        for from in PLAYER {
            let stack = &self.slots[from];
            let paid = &self.slots[slot];
            if !merchant::accepts(cost, stack)
                || !paid.is_empty() && !stack.are_items_and_components_equal(paid)
            {
                continue;
            }
            let max = stack.get_max_stack_size();
            let before = if paid.is_empty() { 0 } else { paid.item_count };
            let moved = max.saturating_sub(before).min(stack.item_count);
            let filled = stack.copy_with_count(before + moved);
            shrink(&mut self.slots[from], moved);
            self.slots[slot].set(filled);
            if before + moved >= max {
                return;
            }
        }
    }

    /// The trade the payment slots pay for now; the result slot stays as it is.
    pub(super) fn match_payment(&mut self) {
        let Some(trades) = &self.trades else {
            return;
        };
        let hint = self.payment.hint;
        let active = trades.paid_for(&self.slots[0], &self.slots[1], hint);
        self.payment = Payment {
            hint,
            active,
            future_xp: active.map_or(0, |index| trades.offers[index].xp),
        };
    }

    /// `MerchantContainer.updateSellItem`: [`Self::match_payment`] and its result.
    pub(super) fn payment_changed(&mut self) {
        if self.kind != ContainerKind::Merchant || self.trades.is_none() {
            return;
        }
        self.match_payment();
        let result = self
            .active_offer()
            .map_or_else(empty, |offer| ItemStack::clone(&offer.result));
        if !stacks_equal(&self.slots[RESULT], &result) {
            self.slots[RESULT].set(result);
        }
    }

    fn active_offer(&self) -> Option<&merchant::Offer> {
        self.trades.as_ref()?.offers.get(self.payment.active?)
    }

    /// Whether `slot` is the result of a trade the client knows, which it takes itself.
    pub(super) fn is_trade_result(&self, slot: usize) -> bool {
        self.kind == ContainerKind::Merchant && slot == RESULT && self.trades.is_some()
    }

    /// `MerchantResultSlot.mayPickup`, with something in it.
    fn may_take_trade(&self) -> bool {
        self.payment.active.is_some() && !self.slots[RESULT].is_empty()
    }

    /// `MerchantResultSlot.onTake`: the price is paid, the stock and the trader's
    /// experience move on, and the next result shows.
    fn trade_taken(&mut self) {
        let Some(index) = self.payment.active else {
            return;
        };
        let Some(trades) = &mut self.trades else {
            return;
        };
        let offer = &mut trades.offers[index];
        let (a, b) = if offer.satisfied_by(&self.slots[0], &self.slots[1]) {
            (0, 1)
        } else {
            (1, 0)
        };
        shrink(&mut self.slots[a], offer.cost_a_count());
        if !offer.cost_b.is_empty() {
            shrink(&mut self.slots[b], offer.cost_b.item_count);
        }
        offer.uses = offer.uses.saturating_add(1);
        trades.xp = trades.xp.saturating_add(offer.xp);
        self.payment_changed();
    }

    /// `ContainerInput.PICKUP` on the result: all of it, whichever button, if the
    /// cursor has room.
    pub(super) fn pickup_trade(
        &mut self,
        button: i8,
        carried: &mut ItemStack,
    ) -> Option<BundleSound> {
        let result = &self.slots[RESULT];
        if bundle::is_bundle(carried) || bundle::is_bundle(result) && button != 0 {
            return bundle::result_click(result, carried, button, self.may_take_trade());
        }
        if !self.may_take_trade() {
            return None;
        }
        if carried.is_empty() {
            *carried = self.slots[RESULT].take();
        } else if result.are_items_and_components_equal(carried)
            && carried
                .get_max_stack_size()
                .saturating_sub(carried.item_count)
                >= result.item_count
        {
            carried.item_count += result.item_count;
            self.slots[RESULT].take();
        } else {
            return None;
        }
        self.trade_taken();
        None
    }

    /// `ContainerInput.SWAP` on the result: into an empty hotbar slot only.
    pub(super) fn swap_trade(&mut self, target: usize) {
        if self.may_take_trade() && self.slots[target].is_empty() {
            self.slots[target] = self.slots[RESULT].take().into();
            self.trade_taken();
        }
    }

    /// `ContainerInput.THROW` on the result: one trade's, or (`all`) as often as it pays.
    pub(super) fn throw_trade(&mut self, all: bool) {
        self.repeat_trade(all, |menu| {
            menu.slots[RESULT].take();
            true
        });
    }

    /// `quickMoveStack`, repeated by `doClick` while the result stays the same item.
    pub(super) fn quick_move_trade(&mut self, index: usize) {
        if index == RESULT {
            self.repeat_trade(true, |menu| {
                let before = menu.slots.clone();
                let mut moving = menu.slots[RESULT].take();
                menu.move_into(&mut moving, PLAYER, true);
                // Not room for all of it: the server decides.
                if !moving.is_empty() {
                    menu.slots = before;
                }
                moving.is_empty()
            });
            return;
        }
        if self.slots[index].is_empty() {
            return;
        }
        let targets = if index < RESULT {
            PLAYER
        } else if MAIN.contains(&index) {
            HOTBAR
        } else {
            MAIN
        };
        let mut moving = self.slots[index].take();
        self.move_into(&mut moving, targets, false);
        self.slots[index] = moving.into();
    }

    /// Takes the result with `take` (which says whether it could), again and again if
    /// `all`, while it is the same item. Each time pays, so it ends.
    fn repeat_trade(&mut self, all: bool, mut take: impl FnMut(&mut Self) -> bool) {
        let item = self.slots[RESULT].item.id;
        while self.may_take_trade() && self.slots[RESULT].item.id == item && take(self) {
            self.trade_taken();
            if !all {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::merchant::tests::trade;
    use super::super::{ClickType, Clicker, Inventory};
    use super::*;
    use pumpkin_data::item::Item;

    fn stack(count: u8, item: &'static Item) -> ItemStack {
        ItemStack::new(count, item)
    }

    /// Bread for 5 emeralds; an emerald for 20 wheat; a sword for 3 emeralds and a book.
    fn farmer() -> OpenContainer {
        let mut menu = OpenContainer::new(1, ContainerKind::Merchant, "Farmer");
        menu.set_offers(Offers {
            offers: vec![
                trade([stack(5, &Item::EMERALD), empty()], stack(6, &Item::BREAD)),
                trade([stack(20, &Item::WHEAT), empty()], stack(1, &Item::EMERALD)),
                trade(
                    [stack(3, &Item::EMERALD), stack(1, &Item::BOOK)],
                    stack(1, &Item::IRON_SWORD),
                ),
            ],
            level: 1,
            xp: 4,
            show_progress: true,
            can_restock: true,
        });
        menu
    }

    fn click(menu: &mut OpenContainer, slot: i16, button: i8, kind: ClickType) -> ItemStack {
        let mut carried = empty();
        menu.click(slot, button, kind, Clicker::default(), &mut carried);
        carried
    }

    fn uses(menu: &OpenContainer) -> Vec<i32> {
        let trades = menu.trades.as_ref().unwrap();
        trades.offers.iter().map(|offer| offer.uses).collect()
    }

    fn xp(menu: &OpenContainer) -> i32 {
        menu.trades.as_ref().unwrap().xp
    }

    fn shown(menu: &OpenContainer, slot: usize) -> (&'static str, u8) {
        let stack = &menu.slots[slot];
        if stack.is_empty() {
            ("", 0)
        } else {
            (stack.item.registry_key, stack.item_count)
        }
    }

    #[test]
    fn the_trades_items_are_shown_without_being_in_a_slot() {
        let mut menu = farmer();
        menu.slots[3] = stack(1, &Item::STONE).into();
        let shown: Vec<_> = menu
            .shown_stacks()
            .map(|stack| stack.item.registry_key)
            .collect();
        let trades = "emerald bread wheat emerald emerald book iron_sword";
        assert_eq!(shown.join(" "), format!("stone {trades}"));
    }

    #[test]
    fn a_picked_trade_is_paid_from_the_whole_inventory() {
        let mut menu = farmer();
        menu.slots[4] = stack(40, &Item::EMERALD).into();
        menu.slots[10] = stack(3, &Item::DIAMOND).into();
        menu.slots[33] = stack(40, &Item::EMERALD).into();
        menu.select_trade(0);
        assert_eq!(shown(&menu, 0), ("emerald", 64));
        assert_eq!(shown(&menu, 4), ("", 0));
        assert_eq!(shown(&menu, 33), ("emerald", 16), "a stack is enough");
        assert_eq!(shown(&menu, 10), ("diamond", 3));
        assert_eq!(shown(&menu, 2), ("bread", 6));
        assert_eq!(menu.future_trader_xp(), 2);
    }

    #[test]
    fn picking_another_trade_gives_the_payment_back_first() {
        let mut menu = farmer();
        menu.slots[3] = stack(5, &Item::EMERALD).into();
        menu.slots[4] = stack(20, &Item::WHEAT).into();
        menu.select_trade(0);
        menu.select_trade(1);
        assert_eq!(shown(&menu, 0), ("wheat", 20));
        assert_eq!(shown(&menu, 38), ("emerald", 5), "from the last slot on");
        assert_eq!(shown(&menu, 2), ("emerald", 1));
        // Not enough for it: the payment waits without a result.
        menu.slots[38].item_count = 2;
        menu.select_trade(0);
        assert_eq!(shown(&menu, 0), ("emerald", 2));
        assert_eq!(shown(&menu, 2), ("", 0));
        assert_eq!(menu.future_trader_xp(), 0);
    }

    #[test]
    fn a_payment_with_no_way_back_stays() {
        let mut menu = farmer();
        for slot in PLAYER {
            menu.slots[slot] = stack(64, &Item::COBBLESTONE).into();
        }
        menu.slots[0] = stack(7, &Item::EMERALD).into();
        menu.select_trade(1);
        assert_eq!(shown(&menu, 0), ("emerald", 7));
    }

    #[test]
    fn taking_the_result_pays_and_counts_the_trade() {
        let mut menu = farmer();
        menu.slots[3] = stack(12, &Item::EMERALD).into();
        menu.select_trade(0);
        // The right button takes all of it too.
        let taken = click(&mut menu, 2, 1, ClickType::Pickup);
        assert_eq!((taken.item.registry_key, taken.item_count), ("bread", 6));
        assert_eq!(shown(&menu, 0), ("emerald", 7));
        assert_eq!(shown(&menu, 2), ("bread", 6), "paid for once more");
        assert_eq!((uses(&menu), xp(&menu)), (vec![1, 0, 0], 6));
    }

    #[test]
    fn the_cursor_takes_more_only_with_room_for_all_of_it() {
        let mut menu = farmer();
        menu.slots[0] = stack(20, &Item::EMERALD).into();
        menu.payment_changed();
        let mut carried = stack(58, &Item::BREAD);
        let take = |menu: &mut OpenContainer, carried: &mut ItemStack| {
            menu.click(2, 0, ClickType::Pickup, Clicker::default(), carried);
        };
        take(&mut menu, &mut carried);
        assert_eq!(carried.item_count, 64);
        take(&mut menu, &mut carried);
        assert_eq!(carried.item_count, 64);
        take(&mut menu, &mut stack(1, &Item::STONE));
        assert_eq!(uses(&menu), [1, 0, 0]);
    }

    #[test]
    fn two_payments_count_in_either_order() {
        let mut menu = farmer();
        menu.slots[0] = stack(2, &Item::BOOK).into();
        menu.slots[1] = stack(4, &Item::EMERALD).into();
        menu.payment_changed();
        assert_eq!(shown(&menu, 2), ("iron_sword", 1));
        click(&mut menu, 2, 0, ClickType::Pickup);
        assert_eq!(shown(&menu, 0), ("book", 1));
        assert_eq!(shown(&menu, 1), ("emerald", 1));
        assert_eq!(shown(&menu, 2), ("", 0));
    }

    #[test]
    fn shift_click_trades_until_the_payment_or_the_stock_runs_out() {
        let mut menu = farmer();
        menu.slots[0] = stack(17, &Item::EMERALD).into();
        menu.payment_changed();
        click(&mut menu, 2, 0, ClickType::QuickMove);
        assert_eq!(uses(&menu), [3, 0, 0]);
        assert_eq!(shown(&menu, 38), ("bread", 18));
        assert_eq!(shown(&menu, 0), ("emerald", 2));

        let mut menu = farmer();
        menu.trades.as_mut().unwrap().offers[0].max_uses = 2;
        menu.slots[0] = stack(64, &Item::EMERALD).into();
        menu.payment_changed();
        click(&mut menu, 2, 0, ClickType::QuickMove);
        assert_eq!(uses(&menu), [2, 0, 0]);
        assert_eq!(shown(&menu, 0), ("emerald", 54));
        assert_eq!(shown(&menu, 2), ("", 0), "sold out");
        assert_eq!(menu.future_trader_xp(), 0);
    }

    #[test]
    fn a_full_inventory_takes_no_trade() {
        let mut menu = farmer();
        for slot in PLAYER {
            menu.slots[slot] = stack(64, &Item::COBBLESTONE).into();
        }
        menu.slots[20] = stack(62, &Item::BREAD).into();
        menu.slots[0] = stack(10, &Item::EMERALD).into();
        menu.payment_changed();
        click(&mut menu, 2, 0, ClickType::QuickMove);
        assert_eq!(uses(&menu), [0, 0, 0]);
        assert_eq!(shown(&menu, 20), ("bread", 62));
        assert_eq!(shown(&menu, 0), ("emerald", 10));
        assert_eq!(shown(&menu, 2), ("bread", 6));
    }

    #[test]
    fn the_drop_and_hotbar_keys_take_the_result_too() {
        let mut menu = farmer();
        menu.slots[0] = stack(64, &Item::EMERALD).into();
        menu.payment_changed();
        click(&mut menu, 2, 0, ClickType::Throw);
        assert_eq!(uses(&menu), [1, 0, 0]);
        click(&mut menu, 2, 4, ClickType::Swap);
        assert_eq!(shown(&menu, 34), ("bread", 6));
        assert_eq!(uses(&menu), [2, 0, 0]);
        click(&mut menu, 2, 4, ClickType::Swap);
        assert_eq!(uses(&menu), [2, 0, 0], "the hotbar slot is taken");
        click(&mut menu, 2, 1, ClickType::Throw);
        assert_eq!(uses(&menu), [12, 0, 0]);
        assert_eq!(shown(&menu, 0), ("emerald", 4));
    }

    #[test]
    fn the_players_stacks_move_between_inventory_and_hotbar() {
        let mut menu = farmer();
        menu.slots[5] = stack(3, &Item::STONE).into();
        click(&mut menu, 5, 0, ClickType::QuickMove);
        assert_eq!(shown(&menu, 30), ("stone", 3));
        click(&mut menu, 30, 0, ClickType::QuickMove);
        assert_eq!(shown(&menu, 3), ("stone", 3));
        menu.slots[1] = stack(4, &Item::STONE).into();
        click(&mut menu, 1, 0, ClickType::QuickMove);
        assert_eq!(shown(&menu, 3), ("stone", 7));
    }

    #[test]
    fn a_double_click_collects_nothing() {
        let mut menu = farmer();
        menu.slots[5] = stack(3, &Item::STONE).into();
        let mut carried = stack(1, &Item::STONE);
        menu.click(6, 0, ClickType::PickupAll, Clicker::default(), &mut carried);
        assert_eq!((carried.item_count, menu.slots[5].item_count), (1, 3));
    }

    #[test]
    fn a_payment_placed_by_hand_or_by_the_server_shows_its_result() {
        let mut menu = farmer();
        let mut carried = stack(5, &Item::EMERALD);
        menu.click(0, 0, ClickType::Pickup, Clicker::default(), &mut carried);
        assert_eq!(shown(&menu, 2), ("bread", 6));
        click(&mut menu, 0, 0, ClickType::Pickup);
        assert_eq!(shown(&menu, 2), ("", 0));
        menu.set_slot(1, 0, stack(20, &Item::WHEAT));
        assert_eq!(shown(&menu, 2), ("emerald", 1));
        // What the server says is in the result slot stays.
        let mut slots = vec![empty(); 39];
        slots[0] = stack(20, &Item::WHEAT);
        slots[2] = stack(2, &Item::EMERALD);
        menu.set_all(2, slots);
        assert_eq!(shown(&menu, 2), ("emerald", 2));
        assert_eq!(menu.future_trader_xp(), 2);
    }

    #[test]
    fn new_offers_keep_the_picked_trade() {
        let mut menu = farmer();
        menu.slots[3] = stack(20, &Item::WHEAT).into();
        menu.select_trade(2);
        menu.slots[0] = stack(20, &Item::WHEAT).into();
        let offers = menu.trades.clone().unwrap();
        menu.set_offers(offers);
        assert_eq!(menu.future_trader_xp(), 0, "only the sword counts");
        menu.select_trade(0);
        assert_eq!(shown(&menu, 0), ("", 0), "no emeralds to pay with");
    }

    #[test]
    fn without_its_offers_nothing_is_predicted() {
        let mut menu = OpenContainer::new(1, ContainerKind::Merchant, "Farmer");
        menu.slots[0] = stack(5, &Item::EMERALD).into();
        menu.slots[2] = stack(6, &Item::BREAD).into();
        assert!(click(&mut menu, 2, 0, ClickType::Pickup).is_empty());
        assert_eq!(shown(&menu, 2), ("bread", 6));
        menu.copy_player_from(&Inventory::default());
        menu.select_trade(0);
        assert_eq!(shown(&menu, 0), ("emerald", 5));
    }
}
