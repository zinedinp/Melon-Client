//! `ClientboundMerchantOffersPacket`: what a trader sells.

use anyhow::Result;
use melon_protocol::packet::Reader;
use melon_protocol::reader::initial_capacity;
use melon_world::inventory::empty;
use melon_world::inventory::merchant::{Offer, Offers};

/// The packet after its container id.
pub(super) fn offers(r: &mut Reader<'_>) -> Result<Offers> {
    let count = r.list_count()?;
    let mut offers = Vec::with_capacity(initial_capacity(count));
    for _ in 0..count {
        offers.push(offer(r)?);
    }
    Ok(Offers {
        offers,
        level: r.var_int()?,
        xp: r.var_int()?,
        show_progress: r.bool()?,
        can_restock: r.bool()?,
    })
}

/// `MerchantOffer.createFromStream`.
fn offer(r: &mut Reader<'_>) -> Result<Offer> {
    let base_cost_a = r.item_cost()?;
    let result = r.item_stack()?;
    let cost_b = if r.bool()? { r.item_cost()? } else { empty() };
    let sold_out = r.bool()?;
    let uses = r.i32_be()?;
    let max_uses = r.i32_be()?;
    Ok(Offer {
        base_cost_a: base_cost_a.into(),
        cost_b: cost_b.into(),
        result: result.into(),
        // `setToOutOfStock`.
        uses: if sold_out { max_uses } else { uses },
        max_uses,
        xp: r.i32_be()?,
        special_price_diff: r.i32_be()?,
        price_multiplier: r.f32_be()?,
        demand: r.i32_be()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;
    use pumpkin_protocol::codec::var_int::VarInt;
    use pumpkin_protocol::java::client::play::{CMerchantOffers, MerchantOffer};
    use pumpkin_protocol::{ClientPacket, ser::NetworkWriteExt};
    use pumpkin_util::version::JavaMinecraftVersion;

    /// Two trades as the server writes them, the first asking for a named item.
    #[test]
    fn the_servers_offers_read_back() {
        let mut ticket = ItemStack::new(1, &Item::PAPER);
        ticket.set_custom_name("Ticket".to_owned());
        let sell = |cost: ItemStack, second: Option<ItemStack>, uses| MerchantOffer {
            base_cost_a: cost.into(),
            output: ItemStack::new(6, &Item::BREAD).into(),
            cost_b: second.map(Into::into),
            reward_exp: true,
            uses,
            max_uses: 12,
            xp: 2,
            special_price: -3,
            price_multiplier: 0.2,
            demand: 4,
        };
        let packet = CMerchantOffers::new(
            VarInt(1),
            vec![
                sell(ticket.clone(), None, 12),
                sell(
                    ItemStack::new(9, &Item::EMERALD),
                    Some(ItemStack::new(1, &Item::BOOK)),
                    5,
                ),
            ],
            VarInt(3),
            VarInt(80),
            true,
            false,
        );
        let mut bytes = Vec::new();
        packet
            .write_packet_data(&mut bytes, &JavaMinecraftVersion::V_26_4)
            .unwrap();
        bytes.write_u8(0xAB).unwrap();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.var_int().unwrap(), 1);
        let read = offers(&mut r).unwrap();
        assert_eq!(r.remaining().len(), 1, "the packet and nothing more");
        assert_eq!((read.level, read.xp), (3, 80));
        assert!(read.show_progress && !read.can_restock);
        let [first, second] = &read.offers[..] else {
            panic!("{} offers", read.offers.len());
        };
        assert!(first.base_cost_a.are_items_and_components_equal(&ticket));
        assert!(first.cost_b.is_empty() && first.out_of_stock());
        assert_eq!(second.cost_b.item.id, Item::BOOK.id);
        assert!(!second.out_of_stock());
        assert_eq!((second.uses, second.max_uses, second.xp), (5, 12, 2));
        // 9 + floor(9 * 4 * 0.2) - 3
        assert_eq!(second.cost_a_count(), 13);
    }
}
