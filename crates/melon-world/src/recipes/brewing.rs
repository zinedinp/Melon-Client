//! Brewing stand recipes from `pumpkin_data`'s `BREWING_RECIPES`, which
//! already lists every potion mix and container mix per container.

use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::potion_brewing::BREWING_RECIPES;

use super::all::{BREWING, Recipe, Slot};
use crate::creative_tabs::potion_stack;

/// Inputs `[ingredient, base potion]`, output `[result]`.
pub(super) fn recipes() -> Vec<Recipe> {
    BREWING_RECIPES
        .iter()
        .map(|r| {
            let ingredient = Slot::of(vec![ItemStack::new(1, r.ingredient)]);
            let base = Slot::of(vec![potion_stack(r.from_item, r.from_potion)]);
            let result = Slot::of(vec![potion_stack(r.to_item, r.to_potion)]);
            Recipe::new(BREWING, vec![ingredient, base], vec![result])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pumpkin_data::data_component_impl::PotionContentsImpl;
    use pumpkin_data::item::Item;
    use pumpkin_data::potion::Potion;
    use pumpkin_data::potion_brewing::{ITEM_RECIPES, POTION_RECIPES};

    use super::*;

    fn potion_of(slot: &Slot) -> Option<(u16, i32)> {
        let stack = slot.stacks.first()?;
        let contents = stack.get_data_component::<PotionContentsImpl>()?;
        Some((stack.item.id, contents.potion_id?))
    }

    #[test]
    fn awkward_from_nether_wart_and_water() {
        let water = (Item::POTION.id, i32::from(Potion::WATER.id));
        let awkward = (Item::POTION.id, i32::from(Potion::AWKWARD.id));
        assert!(recipes().iter().any(|r| {
            r.inputs[0].has(Item::NETHER_WART.id)
                && potion_of(&r.inputs[1]) == Some(water)
                && potion_of(&r.outputs[0]) == Some(awkward)
        }));
    }

    #[test]
    fn container_mixes_are_included() {
        let recipes = recipes();
        assert!(recipes.iter().any(|r| {
            r.inputs[0].has(Item::GUNPOWDER.id) && r.outputs[0].has(Item::SPLASH_POTION.id)
        }));
        assert!(recipes.iter().any(|r| {
            r.inputs[0].has(Item::DRAGON_BREATH.id) && r.outputs[0].has(Item::LINGERING_POTION.id)
        }));
        // `BREWING_RECIPES` already expands these; read them here if that changes.
        assert!(ITEM_RECIPES.is_empty() && POTION_RECIPES.is_empty());
    }
}
