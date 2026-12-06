//! `RecipeBookType`, `RecipeBookCategory` and the books' tabs, and their registries.

use pumpkin_data::item::Item;

use super::registry::{Registered, Registry};
use super::vanilla_display::{CRAFTING, FURNACE};
use crate::inventory::ContainerKind;

/// A registered recipe book (`RecipeBookType`), by its id in [`BOOK_TYPES`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BookType(pub u16);

impl BookType {
    pub const CRAFTING: Self = Self(0);
    pub const FURNACE: Self = Self(1);
    pub const BLAST_FURNACE: Self = Self(2);
    pub const SMOKER: Self = Self(3);

    #[must_use]
    pub fn index(self) -> usize {
        usize::from(self.0)
    }

    #[must_use]
    pub fn info(self) -> Option<&'static BookTypeInfo> {
        BOOK_TYPES.get(self.index())
    }

    /// The book of a menu of `kind` (`RecipeBookMenu.getRecipeBookType`).
    #[must_use]
    pub fn for_menu(kind: ContainerKind) -> Option<Self> {
        BOOK_TYPES
            .find_by(|b| b.menu == Some(kind))
            .and_then(|(id, _)| Some(Self(u16::try_from(id).ok()?)))
    }

    /// The book the settings packets number `wire` (a `RecipeBookType` ordinal).
    #[must_use]
    pub fn from_wire(wire: u8) -> Option<Self> {
        BOOK_TYPES
            .find_by(|b| b.wire == Some(wire))
            .and_then(|(id, _)| Some(Self(u16::try_from(id).ok()?)))
    }

    /// Its tabs, in the order registered (`RecipeBookComponent.tabInfos`).
    #[must_use]
    pub fn tabs(self) -> Vec<&'static TabInfo> {
        TABS.entries()
            .into_iter()
            .filter(|t| t.book == self)
            .collect()
    }
}

/// A registered recipe book: which menu it sits beside and how it fills it
/// (`RecipeBookComponent` and its screen).
#[derive(Debug)]
pub struct BookTypeInfo {
    /// The name, `namespace:path`.
    pub name: &'static str,
    /// Its `RecipeBookType` ordinal in the settings packets; `None` for a
    /// book the server can't know, whose settings stay on the client.
    pub wire: Option<u8>,
    /// The menu it belongs to; `None` for one a mod opens itself.
    pub menu: Option<ContainerKind>,
    /// The recipe displays it lists, by their
    /// [`placement`](super::RecipeDisplayImpl::placement) (`canDisplay`).
    pub placement: &'static str,
    /// The input grid's width (`getGridWidth`); the inventory's is 2.
    pub grid: usize,
    /// Whether the input grid's items count as stock (`fillCraftSlotsStackedContents`).
    pub grid_in_stock: bool,
    /// The menu slots of the result and of input 0 (`getResultSlot`, `getInputGridSlots`).
    pub result_slot: usize,
    pub first_input: usize,
    /// The filter button's tooltip while filtering (`getRecipeFilterName`).
    pub filter_name: &'static str,
    /// The filter buttons' sprites, `recipe_book/<prefix>filter_enabled`... (`getFilterButtonTextures`).
    pub filter_sprites: &'static str,
    /// The popup's buttons, `recipe_book/<name>_overlay`...
    pub overlay_sprites: &'static str,
    /// The toggle button's x in the menu (`getRecipeBookButtonPosition`).
    pub toggle_x: f32,
}

impl Registered for BookTypeInfo {
    type Key = &'static str;

    fn key(&self) -> &'static str {
        self.name
    }
}

/// A registered recipe book category (`RecipeBookCategory`), by its network id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Category(pub u16);

impl Category {
    pub const CRAFTING_BUILDING_BLOCKS: Self = Self(0);
    pub const CRAFTING_REDSTONE: Self = Self(1);
    pub const CRAFTING_EQUIPMENT: Self = Self(2);
    pub const CRAFTING_MISC: Self = Self(3);
    pub const FURNACE_FOOD: Self = Self(4);
    pub const FURNACE_BLOCKS: Self = Self(5);
    pub const FURNACE_MISC: Self = Self(6);
    pub const BLAST_FURNACE_BLOCKS: Self = Self(7);
    pub const BLAST_FURNACE_MISC: Self = Self(8);
    pub const SMOKER_FOOD: Self = Self(9);
    pub const STONECUTTER: Self = Self(10);
    pub const SMITHING: Self = Self(11);
    pub const CAMPFIRE: Self = Self(12);

    /// The category with network id `id`, if one is registered.
    #[must_use]
    pub fn from_wire(id: i32) -> Option<Self> {
        let id = u16::try_from(id).ok()?;
        CATEGORIES.get(usize::from(id)).map(|_| Self(id))
    }

    #[must_use]
    pub fn info(self) -> Option<&'static CategoryInfo> {
        CATEGORIES.get(usize::from(self.0))
    }

    /// The book whose search tab lists it (`SearchRecipeBookCategory.includedCategories`).
    #[must_use]
    pub fn book(self) -> Option<BookType> {
        self.info().and_then(|c| c.search)
    }

    /// Its registry name.
    #[must_use]
    pub fn name(self) -> &'static str {
        self.info().map_or("", |c| c.name)
    }
}

/// A registered recipe book category.
#[derive(Debug)]
pub struct CategoryInfo {
    /// The registry name, `namespace:path`.
    pub name: &'static str,
    /// The book whose search tab includes it, if one does.
    pub search: Option<BookType>,
}

impl Registered for CategoryInfo {
    type Key = &'static str;

    fn key(&self) -> &'static str {
        self.name
    }
}

/// What a tab lists (`ExtendedRecipeBookCategory`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    /// Every category of a book (`SearchRecipeBookCategory`).
    Search(BookType),
    Category(Category),
}

impl Tab {
    /// The tabs a book shows, in order.
    #[must_use]
    pub fn of(book: BookType) -> Vec<Self> {
        book.tabs().into_iter().map(|t| t.tab).collect()
    }

    /// Whether it lists `category`, whose search tab is `search`'s.
    pub(crate) fn includes(self, category: Category, search: Option<BookType>) -> bool {
        match self {
            Self::Search(book) => search == Some(book),
            Self::Category(c) => c == category,
        }
    }
}

/// A tab of a book and its one or two icons (`RecipeBookComponent.TabInfo`).
#[derive(Debug)]
pub struct TabInfo {
    pub book: BookType,
    pub tab: Tab,
    pub icons: Vec<&'static Item>,
}

impl Registered for TabInfo {
    type Key = (BookType, Tab);

    fn key(&self) -> (BookType, Tab) {
        (self.book, self.tab)
    }
}

/// The recipe books (`RecipeBookType`, in its order). A mod registers its
/// machine's book with `BOOK_TYPES.register(BookTypeInfo { .. })`, then its
/// tabs with [`TABS`].
pub static BOOK_TYPES: Registry<BookTypeInfo> = Registry::new(vanilla_books);

/// `minecraft:recipe_book_category` (`RecipeBookCategories`, in its order).
/// A mod registers a category with `CATEGORIES.register(CategoryInfo { .. })`;
/// its id is the one the server's `minecraft:recipe_book_category` sync gives it.
pub static CATEGORIES: Registry<CategoryInfo> = Registry::new(vanilla_categories);

/// The books' tabs, each book's in order (the screens' `TABS`). A mod adds a
/// tab, to its own book or vanilla's, with `TABS.register(TabInfo { .. })`.
pub static TABS: Registry<TabInfo> = Registry::new(vanilla_tabs);

fn vanilla_books() -> Vec<BookTypeInfo> {
    // The grid, result and first input come from the embedded layouts.
    let slots = |menu: &str| {
        let layout = super::layouts::vanilla(menu).expect("vanilla's menus have layouts");
        (
            layout.grid.map_or(1, |(width, _)| width),
            layout.result.unwrap_or_default(),
            layout.inputs.first().copied().unwrap_or_default(),
        )
    };
    let (grid, result_slot, first_input) = slots("minecraft:crafting");
    let crafting = BookTypeInfo {
        name: "minecraft:crafting",
        wire: Some(0),
        menu: Some(ContainerKind::Crafting),
        placement: CRAFTING,
        grid,
        grid_in_stock: true,
        result_slot,
        first_input,
        filter_name: "gui.recipebook.toggleRecipes.craftable",
        filter_sprites: "",
        overlay_sprites: "crafting",
        toggle_x: 5.0,
    };
    let furnace = |name, wire, menu: ContainerKind, filter_name| {
        let (grid, result_slot, first_input) = slots(menu.menu_id().unwrap_or_default());
        BookTypeInfo {
            name,
            wire: Some(wire),
            menu: Some(menu),
            placement: FURNACE,
            grid,
            grid_in_stock: false,
            result_slot,
            first_input,
            filter_name,
            filter_sprites: "furnace_",
            overlay_sprites: "furnace",
            toggle_x: 20.0,
        }
    };
    vec![
        crafting,
        furnace(
            "minecraft:furnace",
            1,
            ContainerKind::Furnace,
            "gui.recipebook.toggleRecipes.smeltable",
        ),
        furnace(
            "minecraft:blast_furnace",
            2,
            ContainerKind::BlastFurnace,
            "gui.recipebook.toggleRecipes.blastable",
        ),
        furnace(
            "minecraft:smoker",
            3,
            ContainerKind::Smoker,
            "gui.recipebook.toggleRecipes.smokable",
        ),
    ]
}

fn vanilla_categories() -> Vec<CategoryInfo> {
    let category = |name, search| CategoryInfo { name, search };
    vec![
        category(
            "minecraft:crafting_building_blocks",
            Some(BookType::CRAFTING),
        ),
        category("minecraft:crafting_redstone", Some(BookType::CRAFTING)),
        category("minecraft:crafting_equipment", Some(BookType::CRAFTING)),
        category("minecraft:crafting_misc", Some(BookType::CRAFTING)),
        category("minecraft:furnace_food", Some(BookType::FURNACE)),
        category("minecraft:furnace_blocks", Some(BookType::FURNACE)),
        category("minecraft:furnace_misc", Some(BookType::FURNACE)),
        category(
            "minecraft:blast_furnace_blocks",
            Some(BookType::BLAST_FURNACE),
        ),
        category(
            "minecraft:blast_furnace_misc",
            Some(BookType::BLAST_FURNACE),
        ),
        category("minecraft:smoker_food", Some(BookType::SMOKER)),
        category("minecraft:stonecutter", None),
        category("minecraft:smithing", None),
        category("minecraft:campfire", None),
    ]
}

/// `CraftingRecipeBookComponent.TABS`, then `FurnaceScreen`'s,
/// `BlastFurnaceScreen`'s and `SmokerScreen`'s.
fn vanilla_tabs() -> Vec<TabInfo> {
    let search = |book| TabInfo {
        book,
        tab: Tab::Search(book),
        icons: vec![&Item::COMPASS],
    };
    let tab = |book, category, icons: &[&'static Item]| TabInfo {
        book,
        tab: Tab::Category(category),
        icons: icons.to_vec(),
    };
    let (c, f, b, s) = (
        BookType::CRAFTING,
        BookType::FURNACE,
        BookType::BLAST_FURNACE,
        BookType::SMOKER,
    );
    vec![
        search(c),
        tab(
            c,
            Category::CRAFTING_EQUIPMENT,
            &[&Item::IRON_AXE, &Item::GOLDEN_SWORD],
        ),
        tab(c, Category::CRAFTING_BUILDING_BLOCKS, &[&Item::BRICKS]),
        tab(
            c,
            Category::CRAFTING_MISC,
            &[&Item::LAVA_BUCKET, &Item::APPLE],
        ),
        tab(c, Category::CRAFTING_REDSTONE, &[&Item::REDSTONE]),
        search(f),
        tab(f, Category::FURNACE_FOOD, &[&Item::PORKCHOP]),
        tab(f, Category::FURNACE_BLOCKS, &[&Item::STONE]),
        tab(
            f,
            Category::FURNACE_MISC,
            &[&Item::LAVA_BUCKET, &Item::EMERALD],
        ),
        search(b),
        tab(b, Category::BLAST_FURNACE_BLOCKS, &[&Item::REDSTONE_ORE]),
        tab(
            b,
            Category::BLAST_FURNACE_MISC,
            &[&Item::IRON_SHOVEL, &Item::GOLDEN_LEGGINGS],
        ),
        search(s),
        tab(s, Category::SMOKER_FOOD, &[&Item::PORKCHOP]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wire_numbers_name_the_categories_and_books() {
        assert_eq!(
            Category::from_wire(0),
            Some(Category::CRAFTING_BUILDING_BLOCKS)
        );
        assert_eq!(Category::from_wire(12), Some(Category::CAMPFIRE));
        assert_eq!(Category::CAMPFIRE.name(), "minecraft:campfire");
        assert_eq!(Category::FURNACE_FOOD.book(), Some(BookType::FURNACE));
        assert_eq!(Category::SMITHING.book(), None);
        assert_eq!(BookType::from_wire(2), Some(BookType::BLAST_FURNACE));
        assert_eq!(
            BookType::for_menu(ContainerKind::Smoker),
            Some(BookType::SMOKER)
        );
        assert_eq!(Tab::of(BookType::SMOKER).len(), 2);
        assert_eq!(
            Tab::of(BookType::CRAFTING),
            [
                Tab::Search(BookType::CRAFTING),
                Tab::Category(Category::CRAFTING_EQUIPMENT),
                Tab::Category(Category::CRAFTING_BUILDING_BLOCKS),
                Tab::Category(Category::CRAFTING_MISC),
                Tab::Category(Category::CRAFTING_REDSTONE),
            ]
        );
    }
}
