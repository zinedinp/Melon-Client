//! A villager's or wandering trader's offers, as `ClientboundMerchantOffersPacket`

use miraculix::cast::Cast;
use pumpkin_data::item_stack::ItemStack;

use crate::item_model::KeyedStack;

/// `MerchantOffer`.
#[derive(Clone)]
pub struct Offer {
    /// `getBaseCostA`; the components it has are the ones the payment must have.
    pub base_cost_a: KeyedStack,
    /// `getCostB`; empty for a trade with one payment.
    pub cost_b: KeyedStack,
    pub result: KeyedStack,
    pub uses: i32,
    pub max_uses: i32,
    pub xp: i32,
    pub special_price_diff: i32,
    pub price_multiplier: f32,
    pub demand: i32,
}

impl Offer {
    /// `isOutOfStock`.
    #[must_use]
    pub fn out_of_stock(&self) -> bool {
        self.uses >= self.max_uses
    }

    /// `getModifiedCostCount`: how much of [`Self::base_cost_a`] it costs now.
    #[must_use]
    pub fn cost_a_count(&self) -> u8 {
        let base = i32::from(self.base_cost_a.item_count);
        let demand = (base.wrapping_mul(self.demand).nearest_as::<f32>() * self.price_multiplier)
            .floor()
            .max(0.0)
            .saturating_as::<i32>();
        let max = i32::from(self.base_cost_a.get_max_stack_size()).max(1);
        base.saturating_add(demand)
            .saturating_add(self.special_price_diff)
            .clamp(1, max)
            .saturating_as::<u8>()
    }

    /// `getCostA`.
    #[must_use]
    pub fn cost_a(&self) -> ItemStack {
        self.base_cost_a.copy_with_count(self.cost_a_count())
    }

    /// `satisfiedBy`.
    #[must_use]
    pub fn satisfied_by(&self, a: &ItemStack, b: &ItemStack) -> bool {
        accepts(&self.base_cost_a, a)
            && a.item_count >= self.cost_a_count()
            && if self.cost_b.is_empty() {
                b.is_empty()
            } else {
                accepts(&self.cost_b, b) && b.item_count >= self.cost_b.item_count
            }
    }
}

/// `ItemCost.test`: the item, with every component the cost names; more don't matter.
#[must_use]
pub(super) fn accepts(cost: &ItemStack, stack: &ItemStack) -> bool {
    !stack.is_empty()
        && stack.item.id == cost.item.id
        && cost.patch.iter().all(|(id, wanted)| {
            wanted.as_ref().is_none_or(|wanted| {
                stack
                    .get_data_component_by_id(*id)
                    .is_some_and(|has| wanted.equal(has))
            })
        })
}

/// `MerchantContainer`'s state beside its three slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Payment {
    /// `selectionHint`: the trade picked last.
    pub hint: usize,
    /// `activeOffer`: the trade the payment is for.
    pub active: Option<usize>,
    /// `futureXp`: the experience taking the result gives the trader.
    pub future_xp: i32,
}

/// The packet's offers with the trader's level and experience.
#[derive(Clone, Default)]
pub struct Offers {
    pub offers: Vec<Offer>,
    /// `villagerLevel`, 1 (novice) to 5 (master).
    pub level: i32,
    pub xp: i32,
    /// Whether the experience bar shows (a villager, not a wandering trader).
    pub show_progress: bool,
    pub can_restock: bool,
}

impl Offers {
    /// `MerchantOffers.getRecipeFor`: the trade picked, or any while that is the first.
    fn matching(&self, a: &ItemStack, b: &ItemStack, hint: usize) -> Option<usize> {
        if hint > 0
            && let Some(offer) = self.offers.get(hint)
        {
            return offer.satisfied_by(a, b).then_some(hint);
        }
        self.offers
            .iter()
            .position(|offer| offer.satisfied_by(a, b))
    }

    /// `MerchantContainer.updateSellItem`: the trade in stock that `first` and `second`,
    /// the payment slots, pay for in either order.
    pub(super) fn paid_for(
        &self,
        first: &ItemStack,
        second: &ItemStack,
        hint: usize,
    ) -> Option<usize> {
        let (a, b) = if first.is_empty() {
            (second, first)
        } else {
            (first, second)
        };
        if a.is_empty() {
            return None;
        }
        let in_stock = |index: &usize| !self.offers[*index].out_of_stock();
        self.matching(a, b, hint)
            .filter(in_stock)
            .or_else(|| self.matching(b, a, hint).filter(in_stock))
    }

    /// Every stack the trade list shows; empty where a trade has no second cost.
    pub(super) fn stacks(&self) -> impl Iterator<Item = &KeyedStack> {
        self.offers
            .iter()
            .flat_map(|offer| [&offer.base_cost_a, &offer.cost_b, &offer.result])
    }
}

/// `NEXT_LEVEL_XP_THRESHOLDS`: the experience each level starts at.
const LEVEL_XP: [i32; 5] = [0, 10, 70, 150, 250];

/// `VillagerData.getMinXpPerLevel`; nothing past the top level.
#[must_use]
pub fn min_xp(level: i32) -> i32 {
    if can_level_up(level) {
        LEVEL_XP[(level - 1).wrapping_as::<usize>()]
    } else {
        0
    }
}

/// `VillagerData.getMaxXpPerLevel`: where the next level starts.
#[must_use]
pub fn max_xp(level: i32) -> i32 {
    if can_level_up(level) {
        LEVEL_XP[level.wrapping_as::<usize>()]
    } else {
        0
    }
}

/// `VillagerData.canLevelUp`.
#[must_use]
pub fn can_level_up(level: i32) -> bool {
    (1..5).contains(&level)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::inventory::empty;
    use pumpkin_data::data_component_impl::CustomNameImpl;
    use pumpkin_data::item::Item;

    /// A trade of `cost` for `result`, 12 times, for 2 experience.
    pub(in crate::inventory) fn trade(cost: [ItemStack; 2], result: ItemStack) -> Offer {
        let [a, b] = cost;
        Offer {
            base_cost_a: a.into(),
            cost_b: b.into(),
            result: result.into(),
            uses: 0,
            max_uses: 12,
            xp: 2,
            special_price_diff: 0,
            price_multiplier: 0.05,
            demand: 0,
        }
    }

    fn emeralds(count: u8, demand: i32, diff: i32, multiplier: f32) -> Offer {
        Offer {
            special_price_diff: diff,
            price_multiplier: multiplier,
            demand,
            ..trade(
                [ItemStack::new(count, &Item::EMERALD), empty()],
                ItemStack::new(1, &Item::BREAD),
            )
        }
    }

    #[test]
    fn demand_raises_the_price_and_reputation_lowers_it() {
        assert_eq!(emeralds(10, 0, 0, 0.05).cost_a().item_count, 10);
        assert_eq!(emeralds(10, 4, 0, 0.05).cost_a().item_count, 12);
        assert_eq!(emeralds(10, 4, -5, 0.05).cost_a().item_count, 7);
        assert_eq!(emeralds(10, -4, 0, 0.05).cost_a().item_count, 10);
    }

    #[test]
    fn a_price_stays_between_one_and_a_stack() {
        assert_eq!(emeralds(2, 0, -50, 0.05).cost_a().item_count, 1);
        assert_eq!(emeralds(60, 100, 0, 1.0).cost_a().item_count, 64);
        assert_eq!(emeralds(60, i32::MAX, i32::MAX, 1.0).cost_a_count(), 64);
    }

    #[test]
    fn levels_start_at_vanillas_experience() {
        assert_eq!((min_xp(1), max_xp(1)), (0, 10));
        assert_eq!((min_xp(4), max_xp(4)), (150, 250));
        assert!(can_level_up(4));
        assert!(!can_level_up(5));
        assert_eq!((min_xp(5), max_xp(5)), (0, 0));
    }

    #[test]
    fn a_payment_covers_the_price_as_it_is_now() {
        let offer = emeralds(10, 4, 0, 0.05);
        let pays = |count| offer.satisfied_by(&ItemStack::new(count, &Item::EMERALD), &empty());
        assert!(!pays(10), "the demand made it 12");
        assert!(pays(12));
        assert!(!offer.satisfied_by(&ItemStack::new(64, &Item::DIAMOND), &empty()));
        let extra = ItemStack::new(1, &Item::BOOK);
        assert!(!offer.satisfied_by(&ItemStack::new(12, &Item::EMERALD), &extra));
    }

    #[test]
    fn a_cost_wants_its_components_and_ignores_others() {
        let named = |name: &str| {
            let mut stack = ItemStack::new(1, &Item::PAPER);
            stack.set_custom_name(name.to_owned());
            stack
        };
        assert!(accepts(&named("ticket"), &named("ticket")));
        assert!(!accepts(&named("ticket"), &named("other")));
        assert!(!accepts(&named("ticket"), &ItemStack::new(1, &Item::PAPER)));
        assert!(accepts(&ItemStack::new(1, &Item::PAPER), &named("ticket")));
        assert!(
            named("ticket")
                .get_data_component::<CustomNameImpl>()
                .is_some()
        );
    }

    #[test]
    fn the_first_trade_picked_means_any_and_a_later_one_only_itself() {
        let offers = Offers {
            offers: vec![
                emeralds(5, 0, 0, 0.0),
                trade(
                    [ItemStack::new(20, &Item::WHEAT), empty()],
                    ItemStack::new(1, &Item::EMERALD),
                ),
            ],
            ..Offers::default()
        };
        let wheat = ItemStack::new(20, &Item::WHEAT);
        assert_eq!(offers.paid_for(&wheat, &empty(), 0), Some(1));
        assert_eq!(offers.paid_for(&empty(), &wheat, 1), Some(1));
        let emeralds = ItemStack::new(5, &Item::EMERALD);
        assert_eq!(offers.paid_for(&emeralds, &empty(), 1), None);
        assert_eq!(offers.paid_for(&emeralds, &empty(), 0), Some(0));
    }
}
