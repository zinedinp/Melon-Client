//! Item stacks on the wire.

use anyhow::{Result, bail};
use miraculix::cast::Cast;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;

use crate::packet::Reader;

impl Reader<'_> {
    /// `ItemStack.OPTIONAL_STREAM_CODEC`, through Pumpkin's decoder.
    ///
    /// # Errors
    ///
    /// When the body ends first or the stack is malformed.
    pub fn item_stack(&mut self) -> Result<ItemStack> {
        ItemStackSerializer::read(self.remaining())
            .map(ItemStackSerializer::to_stack)
            .map_err(|e| anyhow::anyhow!("item stack: {e}"))
    }

    /// `Item.STREAM_CODEC`: the item's registry number.
    ///
    /// # Errors
    ///
    /// When the body ends first or the number names no item.
    pub fn item_by_id(&mut self) -> Result<&'static Item> {
        let id = self.var_int()?;
        match u16::try_from(id).ok().and_then(Item::from_id) {
            Some(item) => Ok(item),
            None => bail!("unknown item {id}"),
        }
    }

    /// `ItemStackTemplate.STREAM_CODEC`.
    ///
    /// # Errors
    ///
    /// When the body ends first or the number names no item.
    pub fn item_template(&mut self) -> Result<ItemStack> {
        let item = self.var_int()?;
        let count = self.var_int()?;
        self.stack_after(&[count, item])
    }

    /// `ItemCost.STREAM_CODEC`: a trade's price, with the components it asks for.
    ///
    /// # Errors
    ///
    /// When the body ends first, the number names no item or a component is malformed.
    pub fn item_cost(&mut self) -> Result<ItemStack> {
        let item = self.item_by_id()?;
        let count = self.var_int()?.clamp(1, 99);
        match self.var_int()? {
            0 => Ok(ItemStack::new(count.wrapping_as::<u8>(), item)),
            // Those of a stack, with none taken away.
            components => self.stack_after(&[count, i32::from(item.id), components, 0]),
        }
    }

    /// A stack whose encoding starts with `head`, not in the body, and goes on in it.
    fn stack_after(&mut self, numbers: &[i32]) -> Result<ItemStack> {
        let mut head = Vec::new();
        for &number in numbers {
            crate::varint::write_var_int(&mut head, number)?;
        }
        let rest = *self.remaining();
        let mut joined = head.clone();
        joined.extend_from_slice(rest);
        let mut slice = joined.as_slice();
        let stack = ItemStackSerializer::read(&mut slice)
            .map(ItemStackSerializer::to_stack)
            .map_err(|e| anyhow::anyhow!("item stack: {e}"))?;
        let used = joined.len() - slice.len() - head.len();
        self.skip(used)?;
        Ok(stack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::data_component_impl::{MaxStackSizeImpl, RepairCostImpl};
    use pumpkin_protocol::java::client::play::MerchantOffer;
    use pumpkin_util::version::JavaMinecraftVersion;

    /// The price of a trade as the server writes it, and what follows it.
    fn wire(cost: ItemStack) -> Vec<u8> {
        let offer = MerchantOffer {
            base_cost_a: cost.into(),
            output: ItemStack::new(1, &Item::EMERALD).into(),
            cost_b: None,
            reward_exp: true,
            uses: 0,
            max_uses: 1,
            xp: 1,
            special_price: 0,
            price_multiplier: 0.0,
            demand: 0,
        };
        let mut bytes = Vec::new();
        offer
            .write(&mut bytes, &JavaMinecraftVersion::V_26_4)
            .expect("an offer");
        bytes
    }

    #[test]
    fn a_price_keeps_its_components_and_ends_where_the_server_ended_it() {
        let mut bottle = ItemStack::new(3, &Item::POTION);
        bottle.set_data_component(RepairCostImpl { cost: 7 });
        bottle.set_data_component(MaxStackSizeImpl { size: 16 });
        for cost in [bottle, ItemStack::new(24, &Item::PAPER)] {
            let bytes = wire(cost.clone());
            let mut r = Reader::new(&bytes);
            let read = r.item_cost().expect("a cost");
            assert_eq!(read.item_count, cost.item_count);
            assert!(read.are_items_and_components_equal(&cost));
            let result = r.item_stack().expect("the result comes next");
            assert_eq!(result.item.id, Item::EMERALD.id);
        }
    }

    #[test]
    fn a_price_of_no_item_is_an_error() {
        let mut bytes = Vec::new();
        for number in [99_999, 1, 0] {
            crate::varint::write_var_int(&mut bytes, number).expect("a Vec");
        }
        assert!(Reader::new(&bytes).item_cost().is_err());
    }
}
