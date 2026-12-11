//! `SlotDisplay` and `RecipeDisplay`, and the registries of their types.

use std::any::Any;
use std::fmt::Debug;
use std::sync::{Arc, LazyLock};

use anyhow::{Result, bail};
use melon_protocol::packet::Reader;
use miraculix::cast::Cast;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::tag::{RegistryKey, get_tag_ids};

use super::registry::{Registered, Registry};
use super::vanilla_display as vanilla;

/// An item stack with the comparison and printing a recipe display needs.
#[derive(Clone)]
pub struct Shown(pub ItemStack);

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        self.0.item.id == other.0.item.id && self.0.item_count == other.0.item_count
    }
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x {}", self.0.item_count, self.0.item.registry_key)
    }
}

/// A `HolderSet<Item>`: a tag the receiver knows, or the items themselves.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemSet {
    Tag(String),
    Items(Vec<&'static Item>),
}

impl ItemSet {
    /// The items in the set, in the registry's order.
    #[must_use]
    pub fn items(&self) -> Vec<&'static Item> {
        match self {
            Self::Items(items) => items.clone(),
            Self::Tag(name) => {
                let name = if name.contains(':') {
                    name.clone()
                } else {
                    format!("minecraft:{name}")
                };
                get_tag_ids(RegistryKey::Item, &name)
                    .into_iter()
                    .flatten()
                    .filter_map(|&id| Item::from_id(id))
                    .collect()
            }
        }
    }

    #[must_use]
    pub fn contains(&self, item: &Item) -> bool {
        match self {
            Self::Items(items) => items.iter().any(|i| i.id == item.id),
            Self::Tag(_) => self.items().iter().any(|i| i.id == item.id),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Items(items) => items.is_empty(),
            Self::Tag(_) => self.items().is_empty(),
        }
    }
}

/// Equality across display types, for the shared handles.
pub trait DynEq: Any {
    fn as_any(&self) -> &dyn Any;

    fn dyn_eq(&self, other: &dyn Any) -> bool;
}

impl<T: Any + PartialEq> DynEq for T {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<T>().is_some_and(|other| self == other)
    }
}

/// What a slot display of one registered type shows (a `SlotDisplay` implementation).
pub trait SlotDisplayImpl: DynEq + Debug + Send + Sync {
    /// Pushes the stacks the slot cycles through (`resolve` into stacks).
    fn collect(&self, out: &mut Vec<ItemStack>);

    /// Whether this is `SlotDisplay.Empty`, which fills no slot.
    fn is_empty(&self) -> bool {
        false
    }
}

/// One slot of a recipe (`SlotDisplay`), of any registered type.
#[derive(Clone, Debug)]
pub struct SlotDisplay(Arc<dyn SlotDisplayImpl>);

impl PartialEq for SlotDisplay {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (*self.0).dyn_eq((*other.0).as_any())
    }
}

impl SlotDisplay {
    pub fn new(display: impl SlotDisplayImpl) -> Self {
        Self(Arc::new(display))
    }

    /// `SlotDisplay.Empty.INSTANCE`.
    #[must_use]
    pub fn empty() -> Self {
        static EMPTY: LazyLock<SlotDisplay> = LazyLock::new(|| SlotDisplay::new(vanilla::Empty));
        EMPTY.clone()
    }

    /// `SlotDisplay.ItemSlotDisplay`.
    #[must_use]
    pub fn item(item: &'static Item) -> Self {
        Self::new(vanilla::ItemSlot(item))
    }

    /// `SlotDisplay.ItemStackSlotDisplay`.
    #[must_use]
    pub fn stack(stack: ItemStack) -> Self {
        Self::new(vanilla::StackSlot(Shown(stack)))
    }

    /// `SlotDisplay.TagSlotDisplay`.
    #[must_use]
    pub fn set(set: ItemSet) -> Self {
        Self::new(vanilla::TagSlot(set))
    }

    /// The item tag a `TagSlotDisplay` names.
    #[must_use]
    pub fn tag(&self) -> Option<&str> {
        match self.downcast::<vanilla::TagSlot>()? {
            vanilla::TagSlot(ItemSet::Tag(tag)) => Some(tag),
            vanilla::TagSlot(ItemSet::Items(_)) => None,
        }
    }

    /// The display as its type, if it is one.
    #[must_use]
    pub fn downcast<T: SlotDisplayImpl>(&self) -> Option<&T> {
        (*self.0).as_any().downcast_ref()
    }

    /// The stacks the slot cycles through (`resolveForStacks`).
    #[must_use]
    pub fn stacks(&self) -> Vec<ItemStack> {
        let mut out = Vec::new();
        self.0.collect(&mut out);
        out
    }

    /// Pushes [`Self::stacks`] onto `out`.
    pub fn collect(&self, out: &mut Vec<ItemStack>) {
        self.0.collect(out);
    }

    /// The first of them, if any (`resolveForFirstStack`).
    #[must_use]
    pub fn first(&self) -> Option<ItemStack> {
        self.stacks().into_iter().next()
    }

    /// Whether `item` is one of the stacks shown.
    #[must_use]
    pub fn shows(&self, item: &Item) -> bool {
        self.stacks().iter().any(|s| s.item.id == item.id)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What a recipe display of one registered type shows and how a book places
/// it (a `RecipeDisplay` implementation).
pub trait RecipeDisplayImpl: DynEq + Debug + Send + Sync {
    /// `RecipeDisplay.result`.
    fn result(&self) -> &SlotDisplay;

    /// The block the recipe is made at (`craftingStation`).
    fn station(&self) -> &SlotDisplay;

    /// The [`placement`](super::BookTypeInfo::placement) of the books that
    /// list it; `None` lists it in none (`canDisplay`).
    fn placement(&self) -> Option<&'static str> {
        None
    }

    /// Whether it fits a `size` x `size` grid (`canDisplay`).
    fn fits(&self, size: usize) -> bool {
        let _ = size;
        true
    }

    /// The inputs by the menu's input index, for a `grid_width` square grid
    /// (`fillGhostRecipe`).
    fn ghost_slots(&self, grid_width: usize) -> Vec<(usize, &SlotDisplay)> {
        let _ = grid_width;
        Vec::new()
    }

    /// The inputs on the recipe book popup's 3x3 mini grid, `(x, y)` and what
    /// goes there (`OverlayRecipeButton`).
    fn mini_grid(&self) -> Vec<((usize, usize), &SlotDisplay)> {
        Vec::new()
    }
}

/// How a whole recipe is drawn (`RecipeDisplay`), of any registered type.
#[derive(Clone, Debug)]
pub struct RecipeDisplay(Arc<dyn RecipeDisplayImpl>);

impl PartialEq for RecipeDisplay {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || (*self.0).dyn_eq((*other.0).as_any())
    }
}

impl RecipeDisplay {
    pub fn new(display: impl RecipeDisplayImpl) -> Self {
        Self(Arc::new(display))
    }

    /// The display as its type, if it is one.
    #[must_use]
    pub fn downcast<T: RecipeDisplayImpl>(&self) -> Option<&T> {
        (*self.0).as_any().downcast_ref()
    }

    #[must_use]
    pub fn result(&self) -> &SlotDisplay {
        self.0.result()
    }

    /// The block the recipe is made at (`craftingStation`).
    #[must_use]
    pub fn station(&self) -> &SlotDisplay {
        self.0.station()
    }

    /// See [`RecipeDisplayImpl::placement`].
    #[must_use]
    pub fn placement(&self) -> Option<&'static str> {
        self.0.placement()
    }

    /// See [`RecipeDisplayImpl::fits`].
    #[must_use]
    pub fn fits(&self, size: usize) -> bool {
        self.0.fits(size)
    }

    /// See [`RecipeDisplayImpl::ghost_slots`].
    #[must_use]
    pub fn ghost_slots(&self, grid_width: usize) -> Vec<(usize, &SlotDisplay)> {
        self.0.ghost_slots(grid_width)
    }

    /// See [`RecipeDisplayImpl::mini_grid`]; empty slots left out.
    #[must_use]
    pub fn mini_grid(&self) -> Vec<((usize, usize), &SlotDisplay)> {
        let mut cells = self.0.mini_grid();
        cells.retain(|(_, s)| !s.is_empty());
        cells
    }
}

/// Deepest nesting of slot displays read (a malformed packet's recursion).
const MAX_DEPTH: u32 = 16;

/// Reads displays off a packet, each by its registered type's decoder.
pub struct DisplayReader<'r, 'a> {
    r: &'r mut Reader<'a>,
    depth: u32,
}

impl<'r, 'a> DisplayReader<'r, 'a> {
    pub fn new(r: &'r mut Reader<'a>) -> Self {
        Self { r, depth: 0 }
    }

    /// The packet, for a decoder's own fields.
    pub fn reader(&mut self) -> &mut Reader<'a> {
        self.r
    }

    /// `SlotDisplay.STREAM_CODEC`: the type's id, then what its decoder reads.
    ///
    /// # Errors
    ///
    /// When the body is malformed, the type unknown or nested too deep.
    pub fn slot(&mut self) -> Result<SlotDisplay> {
        if self.depth > MAX_DEPTH {
            bail!("slot display nested too deep");
        }
        let id = self.r.var_int()?;
        let Some(kind) = usize::try_from(id).ok().and_then(|i| SLOT_TYPES.get(i)) else {
            bail!("unknown slot display type {id}");
        };
        self.depth += 1;
        let slot = (kind.decode)(self);
        self.depth -= 1;
        slot
    }

    /// A list of slot displays (`SlotDisplay.STREAM_CODEC.apply(list())`).
    ///
    /// # Errors
    ///
    /// As [`Self::slot`].
    pub fn slots(&mut self) -> Result<Vec<SlotDisplay>> {
        let count = self.r.list_count()?;
        let mut list = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            list.push(self.slot()?);
        }
        Ok(list)
    }

    /// `RecipeDisplay.STREAM_CODEC`.
    ///
    /// # Errors
    ///
    /// When the body is malformed or the type unknown.
    pub fn recipe(&mut self) -> Result<RecipeDisplay> {
        let id = self.r.var_int()?;
        let Some(kind) = usize::try_from(id).ok().and_then(|i| RECIPE_TYPES.get(i)) else {
            bail!("unknown recipe display type {id}");
        };
        (kind.decode)(self)
    }

    /// `ByteBufCodecs.holderSet(ITEM)`.
    ///
    /// # Errors
    ///
    /// When the body is malformed.
    pub fn item_set(&mut self) -> Result<ItemSet> {
        read_item_set(self.r)
    }
}

/// `ByteBufCodecs.holderSet(ITEM)`.
///
/// # Errors
///
/// When the body is malformed.
pub fn read_item_set(r: &mut Reader<'_>) -> Result<ItemSet> {
    let n = r.var_int()?;
    if n == 0 {
        return Ok(ItemSet::Tag(r.string()?));
    }
    let Ok(count) = usize::try_from(n.wrapping_sub(1)) else {
        bail!("negative holder set size {}", n.wrapping_sub(1));
    };
    let mut items = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        items.push(r.item_by_id()?);
    }
    Ok(ItemSet::Items(items))
}

/// A registered slot display type (`SlotDisplay.Type`).
#[derive(Debug)]
pub struct SlotType {
    /// The registry name, `namespace:path`.
    pub name: &'static str,
    /// Reads the type's fields (its `streamCodec`).
    pub decode: fn(&mut DisplayReader<'_, '_>) -> Result<SlotDisplay>,
}

impl Registered for SlotType {
    type Key = &'static str;

    fn key(&self) -> &'static str {
        self.name
    }
}

/// A registered recipe display type (`RecipeDisplay.Type`).
#[derive(Debug)]
pub struct RecipeType {
    /// The registry name, `namespace:path`.
    pub name: &'static str,
    /// Reads the type's fields (its `streamCodec`).
    pub decode: fn(&mut DisplayReader<'_, '_>) -> Result<RecipeDisplay>,
}

impl Registered for RecipeType {
    type Key = &'static str;

    fn key(&self) -> &'static str {
        self.name
    }
}

/// `minecraft:slot_display` (`SlotDisplays.bootstrap`). A mod registers its
/// type with `SLOT_TYPES.register(SlotType { name, decode })` before
/// connecting; its decoder returns a [`SlotDisplay::new`] of its own
/// [`SlotDisplayImpl`].
pub static SLOT_TYPES: Registry<SlotType> = Registry::new(vanilla::slot_types);

/// `minecraft:recipe_display` (`RecipeDisplays.bootstrap`). A mod registers
/// its type with `RECIPE_TYPES.register(RecipeType { name, decode })` before
/// connecting; its decoder returns a [`RecipeDisplay::new`] of its own
/// [`RecipeDisplayImpl`], whose `placement` names the books that list it.
pub static RECIPE_TYPES: Registry<RecipeType> = Registry::new(vanilla::recipe_types);

/// `PlaceRecipeHelper.placeRecipe`: `(grid index, x, y)` for each of the
/// first `entries` cells of a `recipe_w x recipe_h` recipe, row by row, in a
/// `grid_w x grid_h` grid. A recipe under half the grid wide or high is
/// centred; the row skip and its index jumps are vanilla's, kept as they are.
#[must_use]
pub fn place_recipe(
    grid_w: usize,
    grid_h: usize,
    recipe_w: usize,
    recipe_h: usize,
    entries: usize,
) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::with_capacity(entries);
    let mut index = 0;
    let mut y = 0;
    while y < grid_h {
        let center_y = (recipe_h.nearest_as::<f32>()) < grid_h.nearest_as::<f32>() / 2.0;
        let start_y = (grid_h.nearest_as::<f32>() / 2.0 - recipe_h.nearest_as::<f32>() / 2.0)
            .floor()
            .saturating_as::<usize>();
        if center_y && start_y > y {
            index += grid_w;
            y += 1;
        }
        for x in 0..grid_w {
            if out.len() == entries {
                return out;
            }
            let center_x = (recipe_w.nearest_as::<f32>()) < grid_w.nearest_as::<f32>() / 2.0;
            let start_x = (grid_w.nearest_as::<f32>() / 2.0 - recipe_w.nearest_as::<f32>() / 2.0)
                .floor()
                .saturating_as::<usize>();
            let (span, add) = if center_x {
                (start_x + recipe_w, start_x <= x && x < start_x + recipe_w)
            } else {
                (recipe_w, x < recipe_w)
            };
            if add {
                out.push((index, x, y));
            } else if span == x {
                index += grid_w - x;
                break;
            }
            index += 1;
        }
        y += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::vanilla::{Composite, Shaped, Shapeless};
    use super::*;

    #[test]
    fn a_composite_lists_every_part_and_a_tag_lists_its_items() {
        let slot = SlotDisplay::new(Composite(vec![
            SlotDisplay::item(&Item::STICK),
            SlotDisplay::empty(),
            SlotDisplay::set(ItemSet::Tag("minecraft:planks".into())),
        ]));
        let stacks = slot.stacks();
        assert!(stacks.len() > 2, "planks are many items");
        assert_eq!(stacks[0].item.id, Item::STICK.id);
        assert!(slot.shows(&Item::OAK_PLANKS));
        assert!(!slot.shows(&Item::DIAMOND));
    }

    #[test]
    fn displays_compare_by_type_and_contents() {
        assert_eq!(SlotDisplay::empty(), SlotDisplay::new(vanilla::Empty));
        assert_eq!(
            SlotDisplay::item(&Item::STICK),
            SlotDisplay::item(&Item::STICK)
        );
        assert_ne!(SlotDisplay::item(&Item::STICK), SlotDisplay::empty());
        assert!(SlotDisplay::empty().is_empty());
    }

    #[test]
    fn place_recipe_centres_what_is_under_half_the_grid() {
        let indices = |w, h| -> Vec<usize> {
            place_recipe(3, 3, w, h, w * h)
                .iter()
                .map(|p| p.0)
                .collect()
        };
        assert_eq!(indices(1, 1), [4]);
        assert_eq!(indices(1, 3), [1, 4, 7]);
        assert_eq!(indices(3, 1), [3, 4, 5]);
        assert_eq!(indices(2, 2), [0, 1, 3, 4]);
        assert_eq!(indices(3, 3), (0..9).collect::<Vec<_>>());
        assert_eq!(
            place_recipe(2, 2, 1, 2, 2)
                .iter()
                .map(|p| p.0)
                .collect::<Vec<_>>(),
            [0, 2]
        );
    }

    #[test]
    fn a_shaped_recipe_keeps_its_shape_in_a_wider_grid() {
        let stick = SlotDisplay::item(&Item::STICK);
        let display = RecipeDisplay::new(Shaped {
            width: 1,
            height: 2,
            ingredients: vec![stick.clone(), stick],
            result: SlotDisplay::item(&Item::LADDER),
            station: SlotDisplay::empty(),
        });
        // One wide: the middle column, as vanilla's `placeRecipe` centres it.
        let slots: Vec<usize> = display.ghost_slots(3).iter().map(|s| s.0).collect();
        assert_eq!(slots, [1, 4]);
        let slots: Vec<usize> = display.ghost_slots(2).iter().map(|s| s.0).collect();
        assert_eq!(slots, [0, 2]);
        assert!(
            display.fits(2)
                && !RecipeDisplay::new(Shapeless {
                    ingredients: vec![SlotDisplay::empty(); 5],
                    result: SlotDisplay::empty(),
                    station: SlotDisplay::empty()
                })
                .fits(2)
        );
    }
}
