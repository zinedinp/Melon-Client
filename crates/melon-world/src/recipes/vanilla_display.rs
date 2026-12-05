//! Vanilla's slot and recipe display types, the registries' defaults.

use anyhow::{Result, bail};
use miraculix::cast::Cast;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use super::display::{
    DisplayReader, ItemSet, RecipeDisplay, RecipeDisplayImpl, RecipeType, Shown, SlotDisplay,
    SlotDisplayImpl, SlotType, place_recipe,
};

/// The crafting grid's [`placement`](super::BookTypeInfo::placement).
pub const CRAFTING: &str = "minecraft:crafting";
/// A furnace's [`placement`](super::BookTypeInfo::placement).
pub const FURNACE: &str = "minecraft:furnace";

/// `SlotDisplay.Empty`.
#[derive(Debug, PartialEq)]
pub struct Empty;

impl SlotDisplayImpl for Empty {
    fn collect(&self, _: &mut Vec<ItemStack>) {}

    fn is_empty(&self) -> bool {
        true
    }
}

/// `SlotDisplay.AnyFuel`.
/// TODO(fuel): the client has no fuel list (`minecraft:cooking_fuel`).
#[derive(Debug, PartialEq)]
pub struct AnyFuel;

impl SlotDisplayImpl for AnyFuel {
    fn collect(&self, _: &mut Vec<ItemStack>) {}
}

/// `SlotDisplay.WithAnyPotion`.
/// TODO(potions): list one stack per potion.
#[derive(Debug, PartialEq)]
pub struct WithAnyPotion(pub SlotDisplay);

impl SlotDisplayImpl for WithAnyPotion {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        self.0.collect(out);
    }
}

/// `SlotDisplay.OnlyWithComponent`.
/// TODO(components): filter by the component once stacks carry theirs.
#[derive(Debug, PartialEq)]
pub struct OnlyWithComponent {
    pub source: SlotDisplay,
    pub component: i32,
}

impl SlotDisplayImpl for OnlyWithComponent {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        self.source.collect(out);
    }
}

/// `SlotDisplay.ItemSlotDisplay`.
#[derive(Debug, PartialEq)]
pub struct ItemSlot(pub &'static Item);

impl SlotDisplayImpl for ItemSlot {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        out.push(ItemStack::new(1, self.0));
    }
}

/// `SlotDisplay.ItemStackSlotDisplay`.
#[derive(Debug, PartialEq)]
pub struct StackSlot(pub Shown);

impl SlotDisplayImpl for StackSlot {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        out.push(self.0.0.clone());
    }
}

/// `SlotDisplay.TagSlotDisplay`: a tag or the items themselves.
#[derive(Debug, PartialEq)]
pub struct TagSlot(pub ItemSet);

impl SlotDisplayImpl for TagSlot {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        out.extend(self.0.items().into_iter().map(|i| ItemStack::new(1, i)));
    }
}

/// `SlotDisplay.DyedSlotDemo`: a dye over a target; shown as the target.
#[derive(Debug, PartialEq)]
pub struct Dyed {
    pub dye: SlotDisplay,
    pub target: SlotDisplay,
}

impl SlotDisplayImpl for Dyed {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        self.target.collect(out);
    }
}

/// `SlotDisplay.SmithingTrimDemoSlotDisplay`: shown as the base.
#[derive(Debug, PartialEq)]
pub struct SmithingTrim {
    pub base: SlotDisplay,
    pub material: SlotDisplay,
    pub pattern: i32,
}

impl SlotDisplayImpl for SmithingTrim {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        self.base.collect(out);
    }
}

/// `SlotDisplay.WithRemainder`: `input`, which leaves `remainder` behind.
#[derive(Debug, PartialEq)]
pub struct WithRemainder {
    pub input: SlotDisplay,
    pub remainder: SlotDisplay,
}

impl SlotDisplayImpl for WithRemainder {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        self.input.collect(out);
    }
}

/// `SlotDisplay.Composite`.
#[derive(Debug, PartialEq)]
pub struct Composite(pub Vec<SlotDisplay>);

impl SlotDisplayImpl for Composite {
    fn collect(&self, out: &mut Vec<ItemStack>) {
        self.0.iter().for_each(|p| p.collect(out));
    }
}

/// `SlotDisplays.bootstrap`, in its order.
pub(super) fn slot_types() -> Vec<SlotType> {
    fn slot(name: &'static str, decode: fn(&mut DisplayReader) -> Result<SlotDisplay>) -> SlotType {
        SlotType { name, decode }
    }
    vec![
        slot("minecraft:empty", |_| Ok(SlotDisplay::empty())),
        slot("minecraft:any_fuel", |_| Ok(SlotDisplay::new(AnyFuel))),
        slot("minecraft:with_any_potion", |r| {
            Ok(SlotDisplay::new(WithAnyPotion(r.slot()?)))
        }),
        slot("minecraft:only_with_component", |r| {
            let source = r.slot()?;
            let component = r.reader().var_int()?;
            Ok(SlotDisplay::new(OnlyWithComponent { source, component }))
        }),
        slot("minecraft:item", |r| {
            Ok(SlotDisplay::item(r.reader().item_by_id()?))
        }),
        slot("minecraft:item_stack", |r| {
            Ok(SlotDisplay::stack(r.reader().item_template()?))
        }),
        slot("minecraft:tag", |r| Ok(SlotDisplay::set(r.item_set()?))),
        slot("minecraft:dyed", |r| {
            let dye = r.slot()?;
            let target = r.slot()?;
            Ok(SlotDisplay::new(Dyed { dye, target }))
        }),
        slot("minecraft:smithing_trim", |r| {
            let base = r.slot()?;
            let material = r.slot()?;
            let pattern = r.reader().var_int()?;
            if pattern == 0 {
                bail!("trim pattern written inline");
            }
            Ok(SlotDisplay::new(SmithingTrim {
                base,
                material,
                pattern: pattern - 1,
            }))
        }),
        slot("minecraft:with_remainder", |r| {
            let input = r.slot()?;
            let remainder = r.slot()?;
            Ok(SlotDisplay::new(WithRemainder { input, remainder }))
        }),
        slot("minecraft:composite", |r| {
            Ok(SlotDisplay::new(Composite(r.slots()?)))
        }),
    ]
}

/// `ShapelessCraftingRecipeDisplay`.
#[derive(Debug, PartialEq)]
pub struct Shapeless {
    pub ingredients: Vec<SlotDisplay>,
    pub result: SlotDisplay,
    pub station: SlotDisplay,
}

impl RecipeDisplayImpl for Shapeless {
    fn result(&self) -> &SlotDisplay {
        &self.result
    }

    fn station(&self) -> &SlotDisplay {
        &self.station
    }

    fn placement(&self) -> Option<&'static str> {
        Some(CRAFTING)
    }

    fn fits(&self, size: usize) -> bool {
        self.ingredients.len() <= size * size
    }

    fn ghost_slots(&self, grid_width: usize) -> Vec<(usize, &SlotDisplay)> {
        self.ingredients
            .iter()
            .take(grid_width * grid_width)
            .enumerate()
            .filter(|(_, s)| !s.is_empty())
            .collect()
    }

    /// `OverlayCraftingRecipeButton.calculateIngredientsPositions`: row by row.
    fn mini_grid(&self) -> Vec<((usize, usize), &SlotDisplay)> {
        self.ingredients
            .iter()
            .enumerate()
            .map(|(i, s)| ((i % 3, i / 3), s))
            .collect()
    }
}

/// `ShapedCraftingRecipeDisplay`: `ingredients` is `width * height` slots, row by row.
#[derive(Debug, PartialEq)]
pub struct Shaped {
    pub width: usize,
    pub height: usize,
    pub ingredients: Vec<SlotDisplay>,
    pub result: SlotDisplay,
    pub station: SlotDisplay,
}

impl RecipeDisplayImpl for Shaped {
    fn result(&self) -> &SlotDisplay {
        &self.result
    }

    fn station(&self) -> &SlotDisplay {
        &self.station
    }

    fn placement(&self) -> Option<&'static str> {
        Some(CRAFTING)
    }

    fn fits(&self, size: usize) -> bool {
        self.width <= size && self.height <= size
    }

    fn ghost_slots(&self, grid_width: usize) -> Vec<(usize, &SlotDisplay)> {
        let cells = place_recipe(
            grid_width,
            grid_width,
            self.width,
            self.height,
            self.ingredients.len(),
        );
        cells
            .into_iter()
            .zip(&self.ingredients)
            .filter(|(_, s)| !s.is_empty())
            .map(|((index, ..), s)| (index, s))
            .collect()
    }

    /// `OverlayCraftingRecipeButton.calculateIngredientsPositions`: placed as on a 3x3 grid.
    fn mini_grid(&self) -> Vec<((usize, usize), &SlotDisplay)> {
        place_recipe(3, 3, self.width, self.height, self.ingredients.len())
            .into_iter()
            .zip(&self.ingredients)
            .map(|((_, x, y), s)| ((x, y), s))
            .collect()
    }
}

/// `FurnaceRecipeDisplay`.
#[derive(Debug, PartialEq)]
pub struct Furnace {
    pub ingredient: SlotDisplay,
    pub fuel: SlotDisplay,
    pub result: SlotDisplay,
    pub station: SlotDisplay,
    pub duration: i32,
    pub experience: f32,
}

impl RecipeDisplayImpl for Furnace {
    fn result(&self) -> &SlotDisplay {
        &self.result
    }

    fn station(&self) -> &SlotDisplay {
        &self.station
    }

    fn placement(&self) -> Option<&'static str> {
        Some(FURNACE)
    }

    fn ghost_slots(&self, _: usize) -> Vec<(usize, &SlotDisplay)> {
        vec![(0, &self.ingredient)]
    }

    /// `OverlaySmeltingRecipeButton`: the one input in the middle.
    fn mini_grid(&self) -> Vec<((usize, usize), &SlotDisplay)> {
        vec![((1, 1), &self.ingredient)]
    }
}

/// `StonecutterRecipeDisplay`.
#[derive(Debug, PartialEq)]
pub struct Stonecutter {
    pub input: SlotDisplay,
    pub result: SlotDisplay,
    pub station: SlotDisplay,
}

impl RecipeDisplayImpl for Stonecutter {
    fn result(&self) -> &SlotDisplay {
        &self.result
    }

    fn station(&self) -> &SlotDisplay {
        &self.station
    }

    fn ghost_slots(&self, _: usize) -> Vec<(usize, &SlotDisplay)> {
        vec![(0, &self.input)]
    }
}

/// `SmithingRecipeDisplay`.
#[derive(Debug, PartialEq)]
pub struct Smithing {
    pub template: SlotDisplay,
    pub base: SlotDisplay,
    pub addition: SlotDisplay,
    pub result: SlotDisplay,
    pub station: SlotDisplay,
}

impl RecipeDisplayImpl for Smithing {
    fn result(&self) -> &SlotDisplay {
        &self.result
    }

    fn station(&self) -> &SlotDisplay {
        &self.station
    }

    fn ghost_slots(&self, _: usize) -> Vec<(usize, &SlotDisplay)> {
        vec![(0, &self.template), (1, &self.base), (2, &self.addition)]
    }
}

/// `RecipeDisplays.bootstrap`, in its order.
pub(super) fn recipe_types() -> Vec<RecipeType> {
    fn recipe(
        name: &'static str,
        decode: fn(&mut DisplayReader) -> Result<RecipeDisplay>,
    ) -> RecipeType {
        RecipeType { name, decode }
    }
    vec![
        recipe("minecraft:crafting_shapeless", |r| {
            let ingredients = r.slots()?;
            Ok(RecipeDisplay::new(Shapeless {
                ingredients,
                result: r.slot()?,
                station: r.slot()?,
            }))
        }),
        recipe("minecraft:crafting_shaped", |r| {
            let width = r.reader().var_int()?.clamp(0, 64).wrapping_as::<usize>();
            let height = r.reader().var_int()?.clamp(0, 64).wrapping_as::<usize>();
            let ingredients = r.slots()?;
            if ingredients.len() != width * height {
                bail!(
                    "shaped recipe display of {width}x{height} has {} slots",
                    ingredients.len()
                );
            }
            Ok(RecipeDisplay::new(Shaped {
                width,
                height,
                ingredients,
                result: r.slot()?,
                station: r.slot()?,
            }))
        }),
        recipe("minecraft:furnace", |r| {
            Ok(RecipeDisplay::new(Furnace {
                ingredient: r.slot()?,
                fuel: r.slot()?,
                result: r.slot()?,
                station: r.slot()?,
                duration: r.reader().var_int()?,
                experience: r.reader().f32_be()?,
            }))
        }),
        recipe("minecraft:stonecutter", |r| {
            Ok(RecipeDisplay::new(Stonecutter {
                input: r.slot()?,
                result: r.slot()?,
                station: r.slot()?,
            }))
        }),
        recipe("minecraft:smithing", |r| {
            Ok(RecipeDisplay::new(Smithing {
                template: r.slot()?,
                base: r.slot()?,
                addition: r.slot()?,
                result: r.slot()?,
                station: r.slot()?,
            }))
        }),
    ]
}
