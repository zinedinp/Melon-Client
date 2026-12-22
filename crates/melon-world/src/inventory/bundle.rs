//! `BundleItem`'s click overrides, run before a plain pickup by
//! `AbstractContainerMenu.tryItemClickBehaviourOverride`.

use super::rules::{empty, split_slot};
use pumpkin_data::data_component_impl::BundleContentsImpl;
use pumpkin_data::item_stack::ItemStack;

/// The sound a bundle click plays (`BundleItem.playInsertSound`,
/// `playInsertFailSound`, `playRemoveOneSound`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundleSound {
    Insert,
    InsertFail,
    RemoveOne,
}

impl BundleSound {
    /// The event, volume and pitch; `random` is `level.random.nextFloat()`,
    /// drawn only for the insert and remove sounds.
    pub fn play(self, random: impl FnOnce() -> f32) -> (&'static str, f32, f32) {
        match self {
            Self::Insert => ("item.bundle.insert", 0.8, 0.8 + random() * 0.4),
            Self::RemoveOne => ("item.bundle.remove_one", 0.8, 0.8 + random() * 0.4),
            Self::InsertFail => ("item.bundle.insert_fail", 1.0, 1.0),
        }
    }
}

/// What `tryItemClickBehaviourOverride` decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Override {
    /// Not taken: the plain pickup runs.
    Pass,
    /// Taken, with the sound to play if any.
    Done(Option<BundleSound>),
}

/// `tryItemClickBehaviourOverride` for a `PICKUP` click. `rules` is the
/// clicked slot's `mayPlace`, giving its `getMaxStackSize` when allowed.
pub(super) fn click(
    slot: &mut ItemStack,
    carried: &mut ItemStack,
    button: i8,
    rules: impl Fn(&ItemStack) -> Option<u8>,
) -> Override {
    click_with(slot, carried, button, rules, true)
}

/// `tryItemClickBehaviourOverride` on a result slot, whose `mayPlace` is
/// false. Its `safeTake` runs `onTake` (crafting), so only the sound is
/// predicted and the slots stay as they are. `may_pickup` is
/// `Slot.mayPickup`, `None` when unknown.
pub(super) fn result_click(
    slot: &ItemStack,
    carried: &ItemStack,
    button: i8,
    may_pickup: Option<bool>,
) -> Option<BundleSound> {
    let sound = |may_pickup| {
        let (mut slot, mut carried) = (slot.clone(), carried.clone());
        match click_with(&mut slot, &mut carried, button, |_| None, may_pickup) {
            Override::Done(sound) => sound,
            Override::Pass => None,
        }
    };
    match may_pickup {
        Some(may_pickup) => sound(may_pickup),
        // Only a sound both answers agree on.
        None => Some(sound(true)).filter(|&s| s == sound(false)).flatten(),
    }
}

/// [`click`] with `Slot.mayPickup`.
fn click_with(
    slot: &mut ItemStack,
    carried: &mut ItemStack,
    button: i8,
    rules: impl Fn(&ItemStack) -> Option<u8>,
    may_pickup: bool,
) -> Override {
    // `ClickAction`: button 0 is `PRIMARY`, anything else `SECONDARY`.
    let primary = button == 0;
    let done = stacked_on_other(carried, slot, primary, &rules, may_pickup);
    if done != Override::Pass {
        return done;
    }
    if is_bundle(slot) {
        let allow = rules(slot).is_some();
        return stacked_on_me(slot, carried, primary, allow);
    }
    Override::Pass
}

/// `BundleItem`s carry the `minecraft:bundles` tag.
fn is_bundle(stack: &ItemStack) -> bool {
    !stack.is_empty()
        && pumpkin_data::tag::Item::MINECRAFT_BUNDLES
            .1
            .contains(&stack.item.id)
}

/// `BUNDLE_CONTENTS.asMutable()` of a bundle.
fn contents(stack: &ItemStack) -> Option<BundleContentsImpl> {
    if !is_bundle(stack) {
        return None;
    }
    stack.get_data_component::<BundleContentsImpl>().cloned()
}

/// `BundleItem.overrideStackedOnOther`: the bundle on the cursor.
fn stacked_on_other(
    bundle: &mut ItemStack,
    slot: &mut ItemStack,
    primary: bool,
    rules: &impl Fn(&ItemStack) -> Option<u8>,
    may_pickup: bool,
) -> Override {
    let Some(mut contents) = contents(bundle) else {
        return Override::Pass;
    };
    let sound = if primary && !slot.is_empty() {
        Some(
            if may_pickup && try_transfer(&mut contents, slot, rules) > 0 {
                BundleSound::Insert
            } else {
                BundleSound::InsertFail
            },
        )
    } else if !primary && slot.is_empty() {
        contents.try_extract().and_then(|removed| {
            let mut rest = safe_insert(slot, removed, rules);
            if rest.is_empty() {
                Some(BundleSound::RemoveOne)
            } else {
                try_insert(&mut contents, &mut rest);
                None
            }
        })
    } else {
        return Override::Pass;
    };
    bundle.set_data_component(contents);
    Override::Done(sound)
}

/// `BundleItem.overrideOtherStackedOnMe`: the bundle in the slot; `allow`
/// is `Slot.allowModification`.
fn stacked_on_me(
    bundle: &mut ItemStack,
    carried: &mut ItemStack,
    primary: bool,
    allow: bool,
) -> Override {
    if primary && carried.is_empty() {
        deselect(bundle);
        return Override::Pass;
    }
    let Some(mut contents) = contents(bundle) else {
        return Override::Pass;
    };
    let sound = if primary {
        Some(if allow && try_insert(&mut contents, carried) > 0 {
            BundleSound::Insert
        } else {
            BundleSound::InsertFail
        })
    } else if carried.is_empty() {
        // `removeOne` only runs when `allowModification`.
        match allow.then(|| contents.try_extract()).flatten() {
            Some(removed) => {
                *carried = removed;
                Some(BundleSound::RemoveOne)
            }
            None => None,
        }
    } else {
        deselect(bundle);
        return Override::Pass;
    };
    bundle.set_data_component(contents);
    Override::Done(sound)
}

/// `BundleItem.toggleSelectedItem(stack, -1)`.
fn deselect(bundle: &mut ItemStack) {
    let Some(mut contents) = contents(bundle) else {
        return;
    };
    if contents.get_selected_item_index() != BundleContentsImpl::NO_SELECTED_ITEM_INDEX {
        contents.toggle_selected_item(BundleContentsImpl::NO_SELECTED_ITEM_INDEX);
        bundle.set_data_component(contents);
    }
}

/// `BundleContents.Mutable.tryInsert`: how many went in.
fn try_insert(contents: &mut BundleContentsImpl, stack: &mut ItemStack) -> u8 {
    let before = stack.item_count;
    if !contents.try_insert(stack) {
        return 0;
    }
    let inserted = before.saturating_sub(stack.item_count);
    if stack.is_empty() {
        *stack = empty();
    }
    inserted
}

/// `BundleContents.Mutable.tryTransfer`: the slot's stack, as much as fits,
/// through `Slot.safeTake`; `Slot.mayPickup` is checked by the caller.
fn try_transfer(
    contents: &mut BundleContentsImpl,
    slot: &mut ItemStack,
    rules: &impl Fn(&ItemStack) -> Option<u8>,
) -> u8 {
    // `getMaxAmountToAdd`, zero unless `canItemBeInBundle`.
    let max = contents.max_amount_to_add(slot);
    // `Slot.tryRemove`: a partial take needs `allowModification`.
    if max == 0 || (rules(slot).is_none() && max < slot.item_count) {
        return 0;
    }
    let mut taken = split_slot(slot, max);
    try_insert(contents, &mut taken)
}

/// `Slot.safeInsert` into an empty slot: the remainder.
fn safe_insert(
    slot: &mut ItemStack,
    mut stack: ItemStack,
    rules: &impl Fn(&ItemStack) -> Option<u8>,
) -> ItemStack {
    let Some(max) = rules(&stack) else {
        return stack;
    };
    let count = stack.item_count.min(max);
    if count == 0 {
        return stack;
    }
    *slot = split_slot(&mut stack, count);
    if stack.is_empty() { empty() } else { stack }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    fn bundle(items: Vec<ItemStack>) -> ItemStack {
        let mut stack = ItemStack::new(1, &Item::BUNDLE);
        stack.set_data_component(BundleContentsImpl::new(items));
        stack
    }

    fn items(stack: &ItemStack) -> Vec<(u16, u8)> {
        stack
            .get_data_component::<BundleContentsImpl>()
            .map_or_else(Vec::new, |c| {
                c.items.iter().map(|i| (i.item.id, i.item_count)).collect()
            })
    }

    const ANY: fn(&ItemStack) -> Option<u8> = |s| Some(s.get_max_stack_size());

    #[test]
    fn a_cursor_bundle_takes_what_fits_and_leaves_the_rest() {
        // 16 ender pearls weigh 1: a bundle holds 64 dirt or 16 pearls.
        let mut cursor = bundle(vec![ItemStack::new(8, &Item::ENDER_PEARL)]);
        let mut slot = ItemStack::new(64, &Item::DIRT);
        let done = click(&mut slot, &mut cursor, 0, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::Insert)));
        assert_eq!(slot.item_count, 32);
        assert_eq!(
            items(&cursor),
            [(Item::DIRT.id, 32), (Item::ENDER_PEARL.id, 8)]
        );
        let done = click(&mut slot, &mut cursor, 0, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::InsertFail)));
        assert_eq!(slot.item_count, 32);
    }

    #[test]
    fn shulker_boxes_never_go_in() {
        let mut cursor = bundle(Vec::new());
        let mut slot = ItemStack::new(1, &Item::SHULKER_BOX);
        let done = click(&mut slot, &mut cursor, 0, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::InsertFail)));
        assert_eq!(slot.item_count, 1);
    }

    #[test]
    fn a_nested_bundle_weighs_a_sixteenth_plus_its_contents() {
        // 1/2 held, the inner bundle weighs 1/4 + 1/16.
        let mut cursor = bundle(vec![ItemStack::new(32, &Item::DIRT)]);
        let mut slot = bundle(vec![ItemStack::new(16, &Item::DIRT)]);
        let done = click(&mut slot, &mut cursor, 0, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::Insert)));
        assert!(slot.is_empty());
        // 3/16 left: 12 dirt.
        let mut dirt = ItemStack::new(64, &Item::DIRT);
        let done = click(&mut dirt, &mut cursor, 0, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::Insert)));
        assert_eq!(dirt.item_count, 52);
    }

    #[test]
    fn right_click_on_an_empty_slot_drops_the_newest_stack() {
        let mut cursor = bundle(vec![
            ItemStack::new(3, &Item::STONE),
            ItemStack::new(5, &Item::DIRT),
        ]);
        let mut slot = empty();
        let done = click(&mut slot, &mut cursor, 1, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::RemoveOne)));
        assert_eq!((slot.item.id, slot.item_count), (Item::STONE.id, 3));
        assert_eq!(items(&cursor), [(Item::DIRT.id, 5)]);
    }

    #[test]
    fn a_slot_that_refuses_the_stack_puts_it_back_silently() {
        let mut cursor = bundle(vec![ItemStack::new(3, &Item::STONE)]);
        let mut slot = empty();
        let done = click(&mut slot, &mut cursor, 1, |_| None);
        assert_eq!(done, Override::Done(None));
        assert!(slot.is_empty());
        assert_eq!(items(&cursor), [(Item::STONE.id, 3)]);
    }

    #[test]
    fn a_slot_bundle_takes_the_cursor_and_gives_one_back() {
        let mut slot = bundle(Vec::new());
        let mut cursor = ItemStack::new(10, &Item::DIRT);
        let done = click(&mut slot, &mut cursor, 0, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::Insert)));
        assert!(cursor.is_empty());
        let done = click(&mut slot, &mut cursor, 1, ANY);
        assert_eq!(done, Override::Done(Some(BundleSound::RemoveOne)));
        assert_eq!(cursor.item_count, 10);
        assert_eq!(items(&slot), []);
        // Empty bundle, empty cursor: right click passes nothing, no sound.
        let mut empty_cursor = empty();
        let done = click(&mut slot, &mut empty_cursor, 1, ANY);
        assert_eq!(done, Override::Done(None));
    }

    #[test]
    fn a_locked_slot_bundle_fails_and_plain_clicks_pass() {
        let mut slot = bundle(Vec::new());
        let mut cursor = ItemStack::new(10, &Item::DIRT);
        let done = click(&mut slot, &mut cursor, 0, |_| None);
        assert_eq!(done, Override::Done(Some(BundleSound::InsertFail)));
        assert_eq!(cursor.item_count, 10);
        let mut nothing = empty();
        assert_eq!(click(&mut slot, &mut nothing, 0, ANY), Override::Pass);
        assert_eq!(click(&mut slot, &mut cursor, 1, ANY), Override::Pass);
        let mut dirt = ItemStack::new(1, &Item::DIRT);
        assert_eq!(click(&mut dirt, &mut cursor, 0, ANY), Override::Pass);
    }

    #[test]
    fn a_cursor_bundle_on_a_result_slot_takes_all_or_fails() {
        let cursor = bundle(vec![ItemStack::new(32, &Item::DIRT)]);
        let sticks = ItemStack::new(4, &Item::STICK);
        let sound = result_click(&sticks, &cursor, 0, Some(true));
        assert_eq!(sound, Some(BundleSound::Insert));
        // `allowModification` is false: no partial take.
        let planks = ItemStack::new(40, &Item::OAK_PLANKS);
        let sound = result_click(&planks, &cursor, 0, Some(true));
        assert_eq!(sound, Some(BundleSound::InsertFail));
        let sound = result_click(&sticks, &cursor, 0, Some(false));
        assert_eq!(sound, Some(BundleSound::InsertFail));
        // Unknown `mayPickup`: only a sound both answers share.
        assert_eq!(result_click(&sticks, &cursor, 0, None), None);
        let sound = result_click(&planks, &cursor, 0, None);
        assert_eq!(sound, Some(BundleSound::InsertFail));
        // Nothing is dropped into it; the plain pickup is the server's.
        assert_eq!(result_click(&empty(), &cursor, 1, Some(true)), None);
        assert_eq!(result_click(&sticks, &cursor, 1, Some(true)), None);
    }

    #[test]
    fn a_result_slot_bundle_fails_on_a_left_click_and_keeps_its_contents() {
        let slot = bundle(vec![ItemStack::new(3, &Item::STONE)]);
        let dirt = ItemStack::new(10, &Item::DIRT);
        let sound = result_click(&slot, &dirt, 0, Some(true));
        assert_eq!(sound, Some(BundleSound::InsertFail));
        assert_eq!(result_click(&slot, &empty(), 1, Some(true)), None);
        // A locked slot's `removeOne` is skipped, not dropped.
        let mut slot = slot;
        let mut cursor = empty();
        let done = click(&mut slot, &mut cursor, 1, |_| None);
        assert_eq!(done, Override::Done(None));
        assert!(cursor.is_empty());
        assert_eq!(items(&slot), [(Item::STONE.id, 3)]);
    }

    #[test]
    fn the_sounds_have_vanilla_volume_and_pitch() {
        assert_eq!(
            BundleSound::Insert.play(|| 0.5),
            ("item.bundle.insert", 0.8, 1.0)
        );
        assert_eq!(
            BundleSound::InsertFail.play(|| unreachable!()),
            ("item.bundle.insert_fail", 1.0, 1.0)
        );
    }
}
