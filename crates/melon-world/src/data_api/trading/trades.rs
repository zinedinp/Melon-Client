//! Villager and wandering trader offers (`mod-client:trading/trades`), from
//! `pumpkin_data::villager`.
//!
//! An offer gives one stack: a random potion (tipped arrows) shows as the
//! plain item, and random enchantments, dyes and stew effects are not told.

use std::sync::{Arc, LazyLock};

use miraculix::cast::Cast;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::potion::Potion;
use pumpkin_data::villager::{
    TRADES_WANDERING_TRADER_BUYING, TRADES_WANDERING_TRADER_COMMON,
    TRADES_WANDERING_TRADER_UNCOMMON, VillagerProfession, VillagerTrade, VillagerTradeItem,
    VillagerTradeModifier,
};

use crate::creative_tabs::potion_stack;

/// One trade.
#[derive(Clone)]
pub struct Offer {
    /// `minecraft:farmer`, `minecraft:wandering_trader`.
    pub profession: String,
    /// 1 to 5; 0 for the wandering trader.
    pub level: u32,
    pub wants: Vec<ItemStack>,
    pub gives: ItemStack,
    pub max_uses: u32,
    pub xp: u32,
    /// Only villagers of these types; empty for all.
    pub villager_types: Vec<String>,
}

static OFFERS: LazyLock<Arc<[Offer]>> = LazyLock::new(|| compute().into());

/// Every villager and wandering trader offer, worked out on first use.
#[must_use]
pub fn offers() -> Arc<[Offer]> {
    OFFERS.clone()
}

fn compute() -> Vec<Offer> {
    let mut offers = Vec::new();
    for profession in (0..).map_while(VillagerProfession::from_i32) {
        for level in 1..=5 {
            let Some(set) = profession.trade_set(level) else {
                continue;
            };
            let name = format!("minecraft:{}", profession.to_name());
            offers.extend(
                set.trades
                    .iter()
                    .map(|trade| offer(trade, &name, level.saturating_as::<u32>())),
            );
        }
    }
    let trader = [
        TRADES_WANDERING_TRADER_BUYING,
        TRADES_WANDERING_TRADER_COMMON,
        TRADES_WANDERING_TRADER_UNCOMMON,
    ];
    offers.extend(
        trader
            .into_iter()
            .flatten()
            .map(|trade| offer(trade, "minecraft:wandering_trader", 0)),
    );
    offers
}

fn offer(trade: &VillagerTrade, profession: &str, level: u32) -> Offer {
    let mut wants = vec![stack(trade.wants)];
    wants.extend(trade.wants_b.map(stack));
    Offer {
        profession: profession.to_owned(),
        level,
        wants,
        gives: gives(trade),
        max_uses: trade.max_uses.saturating_as::<u32>(),
        xp: trade.xp.saturating_as::<u32>(),
        villager_types: trade
            .allowed_types
            .iter()
            .map(|t| format!("minecraft:{}", t.to_name()))
            .collect(),
    }
}

fn stack(item: VillagerTradeItem) -> ItemStack {
    ItemStack::new(item.count.saturating_as::<u8>(), item.item)
}

/// The result, holding its potion when the trade names one.
fn gives(trade: &VillagerTrade) -> ItemStack {
    let VillagerTradeModifier::Potion(name) = trade.modifier else {
        return stack(trade.gives);
    };
    Potion::from_name(name.strip_prefix("minecraft:").unwrap_or(name)).map_or_else(
        || stack(trade.gives),
        |potion| {
            let mut s = potion_stack(trade.gives.item, potion);
            s.item_count = trade.gives.count.saturating_as::<u8>();
            s
        },
    )
}

#[cfg(test)]
mod tests {
    use pumpkin_data::item::Item;

    use super::*;

    #[test]
    fn farmer_buys_wheat_at_level_1() {
        let found = offers().iter().any(|o| {
            o.profession == "minecraft:farmer"
                && o.level == 1
                && o.wants
                    .first()
                    .is_some_and(|s| s.item.id == Item::WHEAT.id && s.item_count == 20)
                && o.gives.item.id == Item::EMERALD.id
                && o.max_uses > 0
        });
        assert!(found);
    }

    #[test]
    fn wandering_trader_and_tipped_arrows() {
        let offers = offers();
        assert!(
            offers
                .iter()
                .any(|o| o.profession == "minecraft:wandering_trader" && o.level == 0)
        );
        assert!(
            offers.iter().any(|o| o.profession == "minecraft:fletcher"
                && o.gives.item.id == Item::TIPPED_ARROW.id)
        );
    }
}
