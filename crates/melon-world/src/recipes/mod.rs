//! Recipes, the way the 26.3 client sees them (`ClientRecipeBook`).
//!
//! The display types, book types, categories and tabs are registries
//! ([`SLOT_TYPES`], [`RECIPE_TYPES`], [`BOOK_TYPES`], [`CATEGORIES`],
//! [`TABS`]): vanilla's entries first, in vanilla's order, then a mod's.

pub mod all;
pub mod book;
mod brewing;
pub mod display;
pub mod layers;
pub mod layouts;
pub mod lookup;
pub mod registry;
pub mod sets;
pub mod tabs;
pub mod vanilla_display;

pub use book::{BookSettings, Collection, Entry, RecipeBook, RecipeId, Stock, TypeSettings};
pub use display::{
    DisplayReader, ItemSet, RECIPE_TYPES, RecipeDisplay, RecipeDisplayImpl, RecipeType, SLOT_TYPES,
    SlotDisplay, SlotDisplayImpl, SlotType,
};
pub use sets::{PropertySet, RecipeSets};
pub use tabs::{
    BOOK_TYPES, BookType, BookTypeInfo, CATEGORIES, Category, CategoryInfo, TABS, Tab, TabInfo,
};
