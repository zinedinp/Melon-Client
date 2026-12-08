//! `mod-client:items/stack`: stacks between the client and modules, their
//! components in vanilla's network encoding.

use melon_world::creative_tabs::intern_item;
use miraculix::cast::Cast;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_protocol::codec::item_stack_seralizer::ItemStackSerializer;

use crate::bindings::stack;
use crate::runtime::state::HostState;

impl stack::Host for HostState {}

/// `namespace:path` of `item`.
pub(crate) fn item_id(item: &Item) -> String {
    let key = item.registry_key;
    if key.contains(':') {
        key.to_owned()
    } else {
        format!("minecraft:{key}")
    }
}

/// The length of the var-int `bytes` start with.
fn var_int_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .position(|b| b & 0x80 == 0)
        .map_or(bytes.len(), |end| end + 1)
}

fn push_var_int(bytes: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        bytes.push((value & 0x7F).saturating_as::<u8>() | 0x80);
        value >>= 7;
    }
    bytes.push(value.saturating_as::<u8>());
}

/// The module's view of `stack`.
pub(crate) fn to_wit(stack: &ItemStack) -> stack::ItemStack {
    let mut components = Vec::new();
    if !stack.patch.is_empty()
        && ItemStackSerializer::from(stack.clone())
            .write(&mut components)
            .is_ok()
    {
        // Count and item first, then the patch.
        let skip = var_int_len(&components);
        let skip = skip + var_int_len(&components[skip..]);
        components.drain(..skip.min(components.len()));
    }
    stack::ItemStack {
        id: item_id(stack.item),
        count: u32::from(stack.item_count),
        components,
    }
}

/// The client's stack for a module's; `None` for an unknown item or a
/// malformed patch. Count 0 stays an empty stack.
pub(crate) fn from_wit(stack: &stack::ItemStack) -> Option<ItemStack> {
    let item = intern_item(&stack.id)?;
    let count = stack.count.saturating_as::<u8>();
    if stack.components.is_empty() {
        return Some(ItemStack::new(count, item));
    }
    // The patch decodes the same for every item: read it under stone's id.
    let mut bytes = vec![1];
    push_var_int(&mut bytes, u32::from(Item::STONE.id));
    bytes.extend_from_slice(&stack.components);
    let mut slice = bytes.as_slice();
    let mut read = ItemStackSerializer::read(&mut slice).ok()?.to_stack();
    read.item = item;
    read.item_count = count;
    Some(read)
}

#[cfg(test)]
mod tests {
    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;

    #[test]
    fn plain_stacks_round_trip() {
        let stack = ItemStack::new(5, &Item::DIAMOND);
        let wit = super::to_wit(&stack);
        assert_eq!(wit.id, "minecraft:diamond");
        assert_eq!(wit.count, 5);
        assert_eq!(wit.components, Vec::<u8>::new());
        let back = super::from_wit(&wit).expect("diamond");
        assert_eq!(back.item.id, Item::DIAMOND.id);
        assert_eq!(back.item_count, 5);
    }

    #[test]
    fn components_round_trip() {
        let stack = melon_world::creative_tabs::potion_stack(
            &Item::POTION,
            &pumpkin_data::potion::Potion::SWIFTNESS,
        );
        let wit = super::to_wit(&stack);
        assert!(!wit.components.is_empty(), "the potion's contents");
        let back = super::from_wit(&wit).expect("potion");
        assert_eq!(super::to_wit(&back), wit);
    }
}
