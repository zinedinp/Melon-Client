//! The recipe packets.

use std::collections::HashMap;

use anyhow::{Result, bail};

use melon_protocol::packet::Reader;
use melon_protocol::reader::initial_capacity;
use melon_world::recipes::display::read_item_set;
use melon_world::recipes::sets::{PropertySet, StonecutterOption};
use melon_world::recipes::{
    BookSettings, Category, DisplayReader, Entry, ItemSet, RecipeDisplay, RecipeId, RecipeSets,
    SlotDisplay, TypeSettings,
};

/// A recipe packet, decoded.
pub enum RecipeEvent {
    /// `ClientboundUpdateRecipesPacket`.
    Update(RecipeSets),
    /// `ClientboundRecipeBookAddPacket`.
    BookAdd {
        entries: Vec<(Entry, u8)>,
        replace: bool,
    },
    /// `ClientboundRecipeBookRemovePacket`.
    BookRemove(Vec<RecipeId>),
    /// `ClientboundRecipeBookSettingsPacket`.
    BookSettings(BookSettings),
    /// `ClientboundPlaceGhostRecipePacket`.
    Ghost {
        container: i32,
        display: RecipeDisplay,
    },
}

/// `ClientboundRecipeBookAddPacket.Entry.FLAG_NOTIFICATION`: a toast shows it.
pub const FLAG_NOTIFICATION: u8 = 1;
pub const FLAG_HIGHLIGHT: u8 = 2;

/// Decodes `pid` if it is a recipe packet.
///
/// # Errors
///
/// When the body is malformed.
pub fn decode(pid: i32, r: &mut Reader) -> Result<Option<RecipeEvent>> {
    use pumpkin_data::packet::clientbound::play as cb;
    Ok(Some(match pid {
        p if p == cb::UPDATE_RECIPES.0 => RecipeEvent::Update(recipe_sets(r)?),
        p if p == cb::RECIPE_BOOK_ADD.0 => {
            let count = r.list_count()?;
            let mut entries = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let entry = recipe_entry(r)?;
                entries.push((entry, r.u8()?));
            }
            RecipeEvent::BookAdd {
                entries,
                replace: r.bool()?,
            }
        }
        p if p == cb::RECIPE_BOOK_REMOVE.0 => {
            let count = r.list_count()?;
            let mut ids = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                ids.push(RecipeId(r.var_int()?));
            }
            RecipeEvent::BookRemove(ids)
        }
        p if p == cb::RECIPE_BOOK_SETTINGS.0 => {
            let mut settings = [TypeSettings::default(); 4];
            for slot in &mut settings {
                *slot = TypeSettings {
                    open: r.bool()?,
                    filtering: r.bool()?,
                };
            }
            RecipeEvent::BookSettings(BookSettings::from_wire(&settings))
        }
        p if p == cb::PLACE_GHOST_RECIPE.0 => RecipeEvent::Ghost {
            container: r.var_int()?,
            display: recipe_display(r)?,
        },
        _ => return Ok(None),
    }))
}

/// `ByteBufCodecs.holderSet(ITEM)`.
pub(crate) fn item_set(r: &mut Reader<'_>) -> Result<ItemSet> {
    read_item_set(r)
}

pub(crate) fn slot_display(r: &mut Reader<'_>) -> Result<SlotDisplay> {
    DisplayReader::new(r).slot()
}

pub(crate) fn recipe_display(r: &mut Reader<'_>) -> Result<RecipeDisplay> {
    DisplayReader::new(r).recipe()
}

/// `RecipeDisplayEntry.STREAM_CODEC`.
pub(crate) fn recipe_entry(r: &mut Reader<'_>) -> Result<Entry> {
    let id = RecipeId(r.var_int()?);
    let display = recipe_display(r)?;
    let group = match r.var_int()? {
        0 => None,
        n => Some(n - 1),
    };
    let category = r.var_int()?;
    let Some(category) = Category::from_wire(category) else {
        bail!("unknown recipe book category {category}");
    };
    let requirements = if r.bool()? {
        let count = r.list_count()?;
        let mut sets = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            sets.push(item_set(r)?);
        }
        Some(sets)
    } else {
        None
    };
    Ok(Entry {
        id,
        display,
        group,
        category,
        requirements,
    })
}

/// `ClientboundUpdateRecipesPacket.STREAM_CODEC`.
///
/// # Errors
///
/// When the body is malformed.
pub fn recipe_sets(r: &mut Reader<'_>) -> Result<RecipeSets> {
    let count = r.list_count()?;
    let mut sets = HashMap::with_capacity(initial_capacity(count));
    for _ in 0..count {
        let name = r.string()?;
        let n = r.list_count()?;
        let mut items = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            items.push(r.item_by_id()?);
        }
        sets.insert(name, PropertySet::new(items));
    }
    let count = r.list_count()?;
    let mut stonecutter = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        stonecutter.push(StonecutterOption {
            input: item_set(r)?,
            display: slot_display(r)?,
        });
    }
    Ok(RecipeSets::new(sets, stonecutter))
}

#[cfg(test)]
mod tests {
    use pumpkin_data::item::Item;
    use pumpkin_data::item_stack::ItemStack;

    use super::*;
    use melon_protocol::varint::write_var_int as var;
    use melon_world::recipes::vanilla_display::{Shaped, StackSlot};

    fn bytes(f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut out = Vec::new();
        f(&mut out);
        out
    }

    #[test]
    fn a_shaped_entry_reads_with_tags_and_items() {
        let planks = "minecraft:planks";
        let body = bytes(|b| {
            var(b, 5).unwrap();
            var(b, 1).unwrap();
            var(b, 1).unwrap();
            var(b, 2).unwrap();
            var(b, 2).unwrap();
            var(b, 6).unwrap();
            var(b, 0).unwrap();
            melon_protocol::reader::write_string(b, planks).unwrap();
            var(b, 4).unwrap();
            var(b, i32::from(Item::STICK.id)).unwrap();
            var(b, 4).unwrap();
            var(b, i32::from(Item::LADDER.id)).unwrap();
            var(b, 0).unwrap();
            var(b, 3).unwrap();
            var(b, 3).unwrap();
            b.push(1);
            var(b, 1).unwrap();
            var(b, 2).unwrap();
            var(b, i32::from(Item::STICK.id)).unwrap();
        });
        let mut r = Reader::new(&body);
        let entry = recipe_entry(&mut r).unwrap();
        assert_eq!(*r.remaining(), [] as [u8; 0]);
        assert_eq!(entry.id, RecipeId(5));
        assert_eq!(entry.group, Some(2));
        assert_eq!(entry.category, Category::CRAFTING_MISC);
        let shaped = entry.display.downcast::<Shaped>().expect("shaped");
        assert_eq!((shaped.width, shaped.height), (1, 2));
        assert!(shaped.ingredients[0].shows(&Item::OAK_PLANKS));
        assert!(shaped.ingredients[1].shows(&Item::STICK));
        assert!(entry.display.result().shows(&Item::LADDER));
        assert_eq!(entry.requirements.as_ref().map(Vec::len), Some(1));
    }

    #[test]
    fn a_template_without_components_reads_as_a_stack() {
        let body = bytes(|b| {
            var(b, 5).unwrap();
            var(b, i32::from(Item::DIAMOND.id)).unwrap();
            var(b, 3).unwrap();
            var(b, 0).unwrap();
            var(b, 0).unwrap();
            var(b, 0).unwrap();
        });
        let mut r = Reader::new(&body);
        let slot = slot_display(&mut r).unwrap();
        let stack = slot.downcast::<StackSlot>().expect("a stack");
        assert_eq!(
            (stack.0.0.item.id, stack.0.0.item_count),
            (Item::DIAMOND.id, 3)
        );
        assert_eq!(slot_display(&mut r).unwrap(), SlotDisplay::empty());
    }

    #[test]
    fn an_update_reads_its_sets_and_stonecutter_options() {
        let body = bytes(|b| {
            var(b, 1).unwrap();
            melon_protocol::reader::write_string(b, "minecraft:furnace_input").unwrap();
            var(b, 2).unwrap();
            var(b, i32::from(Item::BEEF.id)).unwrap();
            var(b, i32::from(Item::IRON_ORE.id)).unwrap();
            var(b, 1).unwrap();
            var(b, 2).unwrap();
            var(b, i32::from(Item::STONE.id)).unwrap();
            var(b, 4).unwrap();
            var(b, i32::from(Item::STONE_SLAB.id)).unwrap();
        });
        let mut r = Reader::new(&body);
        let sets = recipe_sets(&mut r).unwrap();
        assert_eq!(*r.remaining(), [] as [u8; 0]);
        assert!(sets.accepts(
            melon_world::recipes::sets::FURNACE_INPUT,
            &ItemStack::new(1, &Item::BEEF)
        ));
        assert_eq!(
            sets.stonecutter_options(&ItemStack::new(1, &Item::STONE))
                .len(),
            1
        );
    }

    #[test]
    fn a_nested_display_that_never_ends_is_refused() {
        let body = bytes(|b| {
            for _ in 0..40 {
                var(b, 10).unwrap();
                var(b, 1).unwrap();
            }
        });
        assert!(slot_display(&mut Reader::new(&body)).is_err());
    }
}
