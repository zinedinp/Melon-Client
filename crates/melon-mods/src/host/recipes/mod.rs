//! `mod-client:recipes/registry`: every recipe the client knows, the
//! server's recipe book marked in; `item-uses` beside it. Plugin
//! counterpart: Pumpkin's `recipe`.

mod item_uses;

use std::sync::Arc;

use melon_world::recipes::all::Recipe;
use melon_world::recipes::lookup::{self, Registry};
use miraculix::cast::Cast;

use crate::bindings::registry;
use crate::host::items::stack::to_wit;
use crate::runtime::state::HostState;

impl HostState {
    fn registry(&self) -> Arc<Registry> {
        lookup::registry(&self.shared.snapshot().book)
    }
}

impl registry::Host for HostState {
    fn revision(&mut self) -> u64 {
        self.registry().revision
    }

    fn all(&mut self) -> Vec<registry::Recipe> {
        self.registry().recipes.iter().map(recipe).collect()
    }
}

fn slots(slots: &[melon_world::recipes::all::Slot]) -> Vec<registry::RecipeSlot> {
    slots
        .iter()
        .map(|slot| registry::RecipeSlot {
            stacks: slot.stacks.iter().map(to_wit).collect(),
            tag: slot.tag.clone(),
            fluid: slot.fluid.clone(),
        })
        .collect()
}

fn recipe(recipe: &Recipe) -> registry::Recipe {
    registry::Recipe {
        id: recipe.id.clone(),
        recipe_type: recipe.recipe_type.clone(),
        inputs: slots(&recipe.inputs),
        outputs: slots(&recipe.outputs),
        shape: recipe
            .shape
            .map(|(w, h)| (w.saturating_as::<u32>(), h.saturating_as::<u32>())),
        values: recipe
            .values
            .iter()
            .map(|&(name, value)| (name.to_owned(), value))
            .collect(),
        book_id: recipe.book.map(|id| id.0.saturating_as::<u32>()),
    }
}
