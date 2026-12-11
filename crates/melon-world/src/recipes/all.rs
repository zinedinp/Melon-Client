//! Every recipe the client knows (`mod-client:recipes/registry`): vanilla's
//! from `pumpkin_data`, the mods' layer and the server's recipe book, each
//! as its input and output slots plus the numbers it carries.

use pumpkin_data::fluid::Fluid;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::recipes::{
    CookingRecipe, CookingRecipeType, CraftingRecipeTypes, RECIPES_COOKING, RECIPES_CRAFTING,
    RECIPES_SMITHING_TRANSFORM, RECIPES_SMITHING_TRIM, RECIPES_STONECUTTING, RecipeIngredientTypes,
    RecipeResultStruct, SpecialCraftingRecipe,
};
use pumpkin_data::tag::{RegistryKey, get_tag_ids};

use rustc_hash::FxHashMap;

use super::book::{Entry, RecipeId};
use super::display::{ItemSet, RecipeDisplay, SlotDisplay};
use super::vanilla_display::{Furnace, Shaped, Shapeless, Smithing, Stonecutter};
use miraculix::cast::Cast;

pub const CRAFTING: &str = "minecraft:crafting";
pub const SMELTING: &str = "minecraft:smelting";
pub const BLASTING: &str = "minecraft:blasting";
pub const SMOKING: &str = "minecraft:smoking";
pub const CAMPFIRE: &str = "minecraft:campfire_cooking";
pub const STONECUTTING: &str = "minecraft:stonecutting";
pub const SMITHING: &str = "minecraft:smithing";
pub const BREWING: &str = "minecraft:brewing";

/// One input or output of a recipe: any of `stacks`.
#[derive(Clone, Default)]
pub struct Slot {
    pub stacks: Vec<ItemStack>,
    /// The item tag the slot takes (`minecraft:planks`), when the recipe
    /// names one.
    pub tag: Option<String>,
    /// The fluid the slot stands for (`minecraft:water`): set when every
    /// stack is that fluid's bucket, which stays among `stacks`.
    pub fluid: Option<String>,
}

impl Slot {
    #[must_use]
    pub fn of(stacks: Vec<ItemStack>) -> Self {
        Self {
            fluid: bucket_fluid(&stacks),
            stacks,
            tag: None,
        }
    }

    /// `stacks`, taken as the members of item tag `tag`.
    #[must_use]
    pub fn tagged(stacks: Vec<ItemStack>, tag: Option<String>) -> Self {
        Self {
            tag,
            ..Self::of(stacks)
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stacks.is_empty()
    }

    /// Whether a stack of `item` is in it.
    #[must_use]
    pub fn has(&self, item: u16) -> bool {
        self.stacks.iter().any(|s| s.item.id == item)
    }
}

/// The fluid `stacks` stand for: the one each of them is the bucket of
/// (`minecraft:water_bucket` holds `minecraft:water`).
fn bucket_fluid(stacks: &[ItemStack]) -> Option<String> {
    let (first, rest) = stacks.split_first()?;
    let fluid = held_fluid(first.item)?;
    rest.iter()
        .all(|s| held_fluid(s.item).is_some_and(|f| f.id == fluid.id))
        .then(|| format!("minecraft:{}", fluid.name))
}

/// The source fluid bucket `item` holds, by its name (`<fluid>_bucket`).
fn held_fluid(item: &Item) -> Option<&'static Fluid> {
    let key = item.registry_key;
    let name = key.strip_prefix("minecraft:").unwrap_or(key);
    let fluid = Fluid::from_registry_key(name.strip_suffix("_bucket")?)?;
    (fluid.id != Fluid::EMPTY.id && !fluid.name.starts_with("flowing_")).then_some(fluid)
}

/// One recipe.
#[derive(Clone)]
pub struct Recipe {
    /// What makes it, `minecraft:crafting`, `minecraft:brewing`...
    pub recipe_type: String,
    /// The recipe's own id, when known.
    pub id: Option<String>,
    /// The ingredients; a shaped recipe's `width * height` row by row.
    pub inputs: Vec<Slot>,
    pub outputs: Vec<Slot>,
    /// A shaped recipe's width and height.
    pub shape: Option<(usize, usize)>,
    /// Numbers it carries: `cooking_time` in ticks, `experience`.
    pub values: Vec<(&'static str, f32)>,
    /// The server's book entry: only those can be placed (`PlaceRecipe`).
    pub book: Option<RecipeId>,
    /// The vanilla display, for the ghost recipe.
    pub display: Option<RecipeDisplay>,
}

impl Recipe {
    #[must_use]
    pub fn new(recipe_type: &str, inputs: Vec<Slot>, outputs: Vec<Slot>) -> Self {
        Self {
            recipe_type: recipe_type.to_owned(),
            id: None,
            inputs,
            outputs,
            shape: None,
            values: Vec::new(),
            book: None,
            display: None,
        }
    }

    /// The value named `name`.
    #[must_use]
    pub fn value(&self, name: &str) -> Option<f32> {
        self.values
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| *v)
    }

    /// What tells two copies of a recipe apart: its type, first output and
    /// the first stack of each input, sorted.
    fn key(&self) -> (String, Option<u16>, Vec<u16>) {
        let mut inputs: Vec<u16> = self
            .inputs
            .iter()
            .filter_map(|s| s.stacks.first().map(|s| s.item.id))
            .collect();
        inputs.sort_unstable();
        let output = self
            .outputs
            .first()
            .and_then(|s| s.stacks.first())
            .map(|s| s.item.id);
        (self.recipe_type.clone(), output, inputs)
    }
}

/// `"minecraft:x"` as an item.
fn item(name: &str) -> Option<&'static Item> {
    crate::creative_tabs::intern_item(name.strip_prefix("minecraft:").unwrap_or(name))
}

/// The tag `ingredient` names, `namespace:path`.
fn ingredient_tag(ingredient: &RecipeIngredientTypes) -> Option<String> {
    let RecipeIngredientTypes::Tagged(tag) = ingredient else {
        return None;
    };
    let tag = tag.strip_prefix('#').unwrap_or(tag);
    Some(if tag.contains(':') {
        tag.to_owned()
    } else {
        format!("minecraft:{tag}")
    })
}

fn ingredient_items(ingredient: &RecipeIngredientTypes) -> Vec<&'static Item> {
    match ingredient {
        RecipeIngredientTypes::Simple(name) => item(name).into_iter().collect(),
        RecipeIngredientTypes::Tagged(_) => {
            let tag = ingredient_tag(ingredient).unwrap_or_default();
            get_tag_ids(RegistryKey::Item, &tag)
                .into_iter()
                .flatten()
                .filter_map(|&id| Item::from_id(id))
                .collect()
        }
        RecipeIngredientTypes::OneOf(names) => names.iter().filter_map(|n| item(n)).collect(),
    }
}

fn input(ingredient: &RecipeIngredientTypes) -> Slot {
    Slot::tagged(
        ingredient_items(ingredient)
            .into_iter()
            .map(|item| ItemStack::new(1, item))
            .collect(),
        ingredient_tag(ingredient),
    )
}

fn slot_display(ingredient: &RecipeIngredientTypes) -> SlotDisplay {
    SlotDisplay::set(ItemSet::Items(ingredient_items(ingredient)))
}

fn result_stack(result: &RecipeResultStruct) -> Option<ItemStack> {
    let item = item(result.id)?;
    let patch = result
        .components
        .iter()
        .map(|(id, component)| (*id, Some(component.clone_dyn())))
        .collect();
    Some(ItemStack::new_with_component(result.count, item, patch))
}

fn output(result: &RecipeResultStruct) -> Vec<Slot> {
    result_stack(result).map_or_else(Vec::new, |stack| vec![Slot::of(vec![stack])])
}

fn station(name: &str) -> SlotDisplay {
    item(name).map_or_else(SlotDisplay::empty, SlotDisplay::item)
}

fn result_display(result: &RecipeResultStruct) -> SlotDisplay {
    result_stack(result).map_or_else(SlotDisplay::empty, SlotDisplay::stack)
}

/// A shapeless recipe from its ingredients, with its vanilla display.
fn shapeless(ingredients: &[&RecipeIngredientTypes], result: &RecipeResultStruct) -> Recipe {
    let mut recipe = Recipe::new(
        CRAFTING,
        ingredients.iter().map(|i| input(i)).collect(),
        output(result),
    );
    recipe.display = Some(RecipeDisplay::new(Shapeless {
        ingredients: ingredients.iter().map(|i| slot_display(i)).collect(),
        result: result_display(result),
        station: station("crafting_table"),
    }));
    recipe
}

/// `RECIPES_CRAFTING`'s entry; special recipes by their own slots.
fn crafting(recipe: &CraftingRecipeTypes) -> Option<Recipe> {
    Some(match recipe {
        CraftingRecipeTypes::CraftingShaped {
            key,
            pattern,
            result,
            ..
        } => {
            let width = pattern.iter().map(|row| row.chars().count()).max()?;
            let cells: Vec<Option<&RecipeIngredientTypes>> = pattern
                .iter()
                .flat_map(|row| {
                    let row: Vec<char> = row.chars().collect();
                    (0..width).map(move |x| row.get(x).copied())
                })
                .map(|c| c.and_then(|c| key.iter().find(|(k, _)| *k == c).map(|(_, v)| v)))
                .collect();
            let mut recipe = Recipe::new(
                CRAFTING,
                cells
                    .iter()
                    .map(|c| c.map_or_else(Slot::default, input))
                    .collect(),
                output(result),
            );
            recipe.shape = Some((width, pattern.len()));
            recipe.display = Some(RecipeDisplay::new(Shaped {
                width,
                height: pattern.len(),
                ingredients: cells
                    .iter()
                    .map(|c| c.map_or_else(SlotDisplay::empty, slot_display))
                    .collect(),
                result: result_display(result),
                station: station("crafting_table"),
            }));
            recipe
        }
        CraftingRecipeTypes::CraftingShapeless {
            ingredients,
            result,
            ..
        } => shapeless(&ingredients.iter().collect::<Vec<_>>(), result),
        CraftingRecipeTypes::CraftingTransmute {
            input,
            material,
            result,
            ..
        } => shapeless(&[input, material], result),
        CraftingRecipeTypes::CraftingDecoratedPot { .. } => {
            let brick = RecipeIngredientTypes::Tagged("minecraft:decorated_pot_ingredients");
            let pot = RecipeResultStruct {
                id: "minecraft:decorated_pot",
                count: 1,
                components: &[],
            };
            let mut recipe = Recipe::new(
                CRAFTING,
                [
                    None,
                    Some(&brick),
                    None,
                    Some(&brick),
                    None,
                    Some(&brick),
                    None,
                    Some(&brick),
                    None,
                ]
                .iter()
                .map(|c| c.map_or_else(Slot::default, input))
                .collect(),
                output(&pot),
            );
            recipe.shape = Some((3, 3));
            recipe
        }
        CraftingRecipeTypes::CraftingSpecial(special) => special_crafting(special)?,
    })
}

/// A special recipe by the slots its data names (JEI shows these by example).
fn special_crafting(special: &SpecialCraftingRecipe) -> Option<Recipe> {
    let (ingredients, result): (Vec<&RecipeIngredientTypes>, &RecipeResultStruct) = match special {
        SpecialCraftingRecipe::Dye {
            target,
            dye,
            result,
        }
        | SpecialCraftingRecipe::FireworkStarFade {
            target,
            dye,
            result,
        } => (vec![target, dye], result),
        SpecialCraftingRecipe::Imbue {
            source,
            material,
            result,
        }
        | SpecialCraftingRecipe::BookCloning {
            source,
            material,
            result,
            ..
        }
        | SpecialCraftingRecipe::MapExtending {
            map: source,
            material,
            result,
        } => (vec![source, material], result),
        SpecialCraftingRecipe::ShieldDecoration {
            banner,
            target,
            result,
        } => (vec![banner, target], result),
        SpecialCraftingRecipe::BannerDuplicate { banner, result } => (vec![banner, banner], result),
        SpecialCraftingRecipe::FireworkStar {
            fuel, dye, result, ..
        } => (vec![fuel, dye], result),
        SpecialCraftingRecipe::FireworkRocket {
            shell,
            fuel,
            result,
            ..
        } => (vec![shell, fuel], result),
        SpecialCraftingRecipe::RepairItem => return None,
    };
    let mut recipe = shapeless(&ingredients, result);
    // The server places none of these.
    recipe.display = None;
    Some(recipe)
}

fn cooking(recipe: &CookingRecipeType) -> Recipe {
    let (kind, furnace, r): (&str, &str, &CookingRecipe) = match recipe {
        CookingRecipeType::Smelting(r) => (SMELTING, "furnace", r),
        CookingRecipeType::Blasting(r) => (BLASTING, "blast_furnace", r),
        CookingRecipeType::Smoking(r) => (SMOKING, "smoker", r),
        CookingRecipeType::CampfireCooking(r) => (CAMPFIRE, "campfire", r),
    };
    let mut out = Recipe::new(kind, vec![input(&r.ingredient)], output(&r.result));
    out.id = Some(r.recipe_id.to_owned());
    out.values = vec![
        ("cooking_time", r.cookingtime.nearest_as::<f32>()),
        ("experience", r.experience),
    ];
    out.display = Some(RecipeDisplay::new(Furnace {
        ingredient: slot_display(&r.ingredient),
        fuel: SlotDisplay::new(super::vanilla_display::AnyFuel),
        result: result_display(&r.result),
        station: station(furnace),
        duration: r.cookingtime,
        experience: r.experience,
    }));
    out
}

/// Every vanilla recipe `pumpkin_data` knows, brewing last.
#[must_use]
pub fn vanilla() -> Vec<Recipe> {
    let mut out: Vec<Recipe> = RECIPES_CRAFTING.iter().filter_map(crafting).collect();
    out.extend(RECIPES_COOKING.iter().map(cooking));
    out.extend(RECIPES_STONECUTTING.iter().map(|r| {
        let mut recipe = Recipe::new(STONECUTTING, vec![input(&r.ingredient)], output(&r.result));
        recipe.display = Some(RecipeDisplay::new(Stonecutter {
            input: slot_display(&r.ingredient),
            result: result_display(&r.result),
            station: station("stonecutter"),
        }));
        recipe
    }));
    out.extend(RECIPES_SMITHING_TRANSFORM.iter().map(|r| {
        let mut recipe = Recipe::new(
            SMITHING,
            vec![input(&r.template), input(&r.base), input(&r.addition)],
            output(&r.result),
        );
        recipe.display = Some(RecipeDisplay::new(Smithing {
            template: slot_display(&r.template),
            base: slot_display(&r.base),
            addition: slot_display(&r.addition),
            result: result_display(&r.result),
            station: station("smithing_table"),
        }));
        recipe
    }));
    out.extend(RECIPES_SMITHING_TRIM.iter().map(|r| {
        // The trimmed piece is the base itself.
        let base = input(&r.base);
        let mut recipe = Recipe::new(
            SMITHING,
            vec![input(&r.template), base.clone(), input(&r.addition)],
            vec![base],
        );
        recipe.id = Some(format!("trim:{}", r.pattern));
        recipe
    }));
    out.extend(super::brewing::recipes());
    out
}

/// A server or layer entry as a recipe: what the display shows.
#[must_use]
pub fn from_entry(entry: &Entry) -> Option<Recipe> {
    let display = &entry.display;
    let slot = |s: &SlotDisplay| {
        let tag = s.tag().map(|tag| {
            if tag.contains(':') {
                tag.to_owned()
            } else {
                format!("minecraft:{tag}")
            }
        });
        Slot::tagged(s.stacks(), tag)
    };
    let mut recipe = if let Some(d) = display.downcast::<Shaped>() {
        let mut r = Recipe::new(
            CRAFTING,
            d.ingredients.iter().map(slot).collect(),
            vec![slot(&d.result)],
        );
        r.shape = Some((d.width, d.height));
        r
    } else if let Some(d) = display.downcast::<Shapeless>() {
        Recipe::new(
            CRAFTING,
            d.ingredients.iter().map(slot).collect(),
            vec![slot(&d.result)],
        )
    } else if let Some(d) = display.downcast::<Furnace>() {
        let station = d.station.first().map(|s| s.item.registry_key);
        let kind = match station {
            Some("blast_furnace") => BLASTING,
            Some("smoker") => SMOKING,
            Some("campfire" | "soul_campfire") => CAMPFIRE,
            _ => SMELTING,
        };
        let mut r = Recipe::new(kind, vec![slot(&d.ingredient)], vec![slot(&d.result)]);
        r.values = vec![
            ("cooking_time", d.duration.nearest_as::<f32>()),
            ("experience", d.experience),
        ];
        r
    } else if let Some(d) = display.downcast::<Stonecutter>() {
        Recipe::new(STONECUTTING, vec![slot(&d.input)], vec![slot(&d.result)])
    } else {
        let d = display.downcast::<Smithing>()?;
        Recipe::new(
            SMITHING,
            vec![slot(&d.template), slot(&d.base), slot(&d.addition)],
            vec![slot(&d.result)],
        )
    };
    recipe.display = Some(display.clone());
    recipe.book = (!entry.id.is_local()).then_some(entry.id);
    Some(recipe)
}

/// `base` with the book's entries marked: each one that equals a recipe of
/// `base` makes it placeable; the others (datapacks, mods) are added.
#[must_use]
pub fn with_book<'a>(base: &[Recipe], entries: impl IntoIterator<Item = &'a Entry>) -> Vec<Recipe> {
    let mut out = base.to_vec();
    let mut by_key: FxHashMap<_, usize> = FxHashMap::default();
    for (i, recipe) in base.iter().enumerate() {
        by_key.entry(recipe.key()).or_insert(i);
    }
    for entry in entries {
        let Some(recipe) = from_entry(entry) else {
            continue;
        };
        match by_key.get(&recipe.key()) {
            Some(&i) if out[i].book.is_none() => {
                out[i].book = recipe.book;
                out[i].display = recipe.display;
            }
            Some(_) => {}
            None => {
                by_key.insert(recipe.key(), out.len());
                out.push(recipe);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_of_buckets_stands_for_their_fluid() {
        let bucket = |item: &'static Item| ItemStack::new(1, item);
        let water = Slot::of(vec![bucket(&Item::WATER_BUCKET)]);
        assert_eq!(water.fluid.as_deref(), Some("minecraft:water"));
        assert!(water.has(Item::WATER_BUCKET.id), "the bucket stays");
        let lava = Slot::tagged(vec![bucket(&Item::LAVA_BUCKET)], None);
        assert_eq!(lava.fluid.as_deref(), Some("minecraft:lava"));
        for none in [
            vec![bucket(&Item::MILK_BUCKET)],
            vec![bucket(&Item::POWDER_SNOW_BUCKET)],
            vec![bucket(&Item::BUCKET)],
            vec![bucket(&Item::WATER_BUCKET), bucket(&Item::LAVA_BUCKET)],
            vec![bucket(&Item::WATER_BUCKET), bucket(&Item::STONE)],
            Vec::new(),
        ] {
            assert_eq!(Slot::of(none).fluid, None);
        }
    }

    #[test]
    fn vanilla_recipes_have_their_slots() {
        let all = vanilla();
        let table = all
            .iter()
            .find(|r| r.recipe_type == CRAFTING && r.outputs[0].has(Item::CRAFTING_TABLE.id))
            .expect("the crafting table recipe");
        assert_eq!(table.shape, Some((2, 2)));
        assert!(table.inputs[0].has(Item::OAK_PLANKS.id));
        assert_eq!(table.inputs[0].tag.as_deref(), Some("minecraft:planks"));
        assert_eq!(table.outputs[0].tag, None);
        let iron = all
            .iter()
            .find(|r| r.recipe_type == SMELTING && r.inputs[0].has(Item::RAW_IRON.id))
            .expect("smelting raw iron");
        assert_eq!(iron.value("cooking_time"), Some(200.0));
        assert!(all.iter().any(|r| r.recipe_type == STONECUTTING));
        assert!(
            all.iter()
                .any(|r| r.recipe_type == SMITHING && r.display.is_some())
        );
        assert!(all.iter().any(|r| r.recipe_type == BREWING));
        let torch = all
            .iter()
            .find(|r| r.outputs.first().is_some_and(|o| o.has(Item::TORCH.id)))
            .unwrap();
        assert_eq!(torch.shape, Some((1, 2)), "narrow shapes keep their width");
    }

    #[test]
    fn book_entries_mark_or_add() {
        let base = vanilla();
        let i = base
            .iter()
            .position(|r| {
                r.outputs
                    .first()
                    .is_some_and(|o| o.has(Item::CRAFTING_TABLE.id))
            })
            .unwrap();
        let entry = |id, display| Entry {
            id: RecipeId(id),
            display,
            group: None,
            category: super::super::tabs::Category::CRAFTING_MISC,
            requirements: None,
        };
        let known = entry(7, base[i].display.clone().unwrap());
        let odd = entry(
            8,
            RecipeDisplay::new(Shapeless {
                ingredients: vec![SlotDisplay::item(&Item::DIRT)],
                result: SlotDisplay::item(&Item::DIAMOND),
                station: SlotDisplay::empty(),
            }),
        );
        let marked = with_book(&base, [&known, &odd]);
        assert_eq!(marked[i].book, Some(RecipeId(7)));
        assert_eq!(marked.len(), base.len() + 1);
        assert_eq!(marked.last().unwrap().book, Some(RecipeId(8)));
    }
}
