//! The recipe registry (`mod-client:recipes/registry`): vanilla's recipes
//! and the mods' layer, built once per layer, with the server's recipe book
//! marked in; made again only when the layer or the book changed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::all::{self, Recipe};
use super::book::RecipeBook;
use super::layers::{self, Layer};

/// Every recipe the client knows.
pub struct Registry {
    /// Changes whenever `recipes` do.
    pub revision: u64,
    pub recipes: Vec<Recipe>,
}

/// Vanilla's and the layer's recipes, and the layer they were made with.
struct Base {
    layer: Arc<Layer>,
    recipes: Arc<Vec<Recipe>>,
}

/// The last registry and what it was made from.
struct Current {
    base: Arc<Vec<Recipe>>,
    book: u64,
    registry: Arc<Registry>,
}

static BASE: Mutex<Option<Base>> = Mutex::new(None);
static CURRENT: Mutex<Option<Current>> = Mutex::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);

/// Vanilla's recipes and the mods' layer; built anew when the layer changed.
fn base() -> Arc<Vec<Recipe>> {
    let layer = layers::current();
    let mut base = BASE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(b) = base.as_ref()
        && Arc::ptr_eq(&b.layer, &layer)
    {
        return b.recipes.clone();
    }
    let mut recipes: Vec<Recipe> = all::vanilla()
        .into_iter()
        .filter(|r| r.display.as_ref().is_none_or(|d| !layer.removes(d)))
        .collect();
    recipes.extend(layer.entries().iter().filter_map(all::from_entry));
    let recipes = Arc::new(recipes);
    *base = Some(Base {
        layer,
        recipes: recipes.clone(),
    });
    recipes
}

/// Builds vanilla's recipes and the mods' layer on this thread, so the
/// first [`registry`] call finds them ready.
pub fn warm() {
    base();
}

/// The recipes with `book`'s entries marked placeable or added.
pub fn registry(book: &RecipeBook) -> Arc<Registry> {
    let base = base();
    let mut current = CURRENT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(c) = current.as_ref()
        && Arc::ptr_eq(&c.base, &base)
        && c.book == book.revision()
    {
        return c.registry.clone();
    }
    let registry = Arc::new(Registry {
        revision: REVISION.fetch_add(1, Ordering::Relaxed) + 1,
        recipes: all::with_book(&base, book.entries()),
    });
    *current = Some(Current {
        base,
        book: book.revision(),
        registry: registry.clone(),
    });
    registry
}

#[cfg(test)]
mod tests {
    use pumpkin_data::item::Item;

    use super::*;
    use crate::recipes::book::{Entry, RecipeId};
    use crate::recipes::tabs::Category;

    #[test]
    fn cached_per_book_revision() {
        let mut book = RecipeBook::default();
        let first = registry(&book);
        assert!(Arc::ptr_eq(&first, &registry(&book)));
        let table = first
            .recipes
            .iter()
            .find(|r| {
                r.outputs
                    .first()
                    .is_some_and(|o| o.has(Item::CRAFTING_TABLE.id))
            })
            .expect("the crafting table recipe");
        assert!(table.book.is_none());
        book.add(Entry {
            id: RecipeId(3),
            display: table.display.clone().expect("a display"),
            group: None,
            category: Category::CRAFTING_MISC,
            requirements: None,
        });
        book.rebuild();
        let second = registry(&book);
        assert_ne!(first.revision, second.revision);
        assert_eq!(first.recipes.len(), second.recipes.len());
        assert!(second.recipes.iter().any(|r| r.book == Some(RecipeId(3))));
    }
}
