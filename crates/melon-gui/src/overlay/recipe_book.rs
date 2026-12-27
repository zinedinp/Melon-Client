//! The recipe book beside a crafting grid or a furnace.

use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

use crate::hud::item_slot;
use crate::nav::{GroupHint, Node, Role};
use crate::overlay::container_input::MouseButtonKind;
use crate::overlay::menu_layout::MenuLayout;
use crate::overlay::{OverlayAction, OverlayDraw};
use crate::screen::TextEvent;
use crate::sprite::GuiSprite;
use crate::text::StyledText;
use crate::widgets::Rect;
use crate::widgets::text_input::TextInput;
use melon_assets::assets::Assets;
use melon_base::gfx::TextureId;
use melon_core::math::angle::PI;
use melon_core::math::argb;
use melon_render::Resources;
use melon_world::recipes::{
    BOOK_TYPES, BookType, BookTypeInfo, RecipeBook, RecipeDisplay, RecipeId, Stock, Tab,
};
use miraculix::cast::Cast;

const WIDTH: f32 = 147.0;
const HEIGHT: f32 = 166.0;
/// `RecipeBookComponent.OFFSET_X_POSITION`.
const OFFSET_X: f32 = 86.0;
/// Recipe buttons on a page, and their pitch.
const PER_PAGE: usize = 20;
const BUTTON: f32 = 25.0;
const TAB_W: f32 = 35.0;
const TAB_H: f32 = 27.0;
/// The search `EditBox` at `(xo + 25, yo + 13)`, `81 x (9 + 5)`; its text
/// 4 and 3 pixels in (`textX`, `textY`).
const SEARCH: (f32, f32, f32, f32) = (25.0, 13.0, 81.0, 14.0);
const SEARCH_TEXT: (f32, f32) = (SEARCH.0 + 4.0, SEARCH.1 + 3.0);
/// Ticks one recipe of a button is shown before the next (`TICKS_TO_SWAP_SLOT`).
const SWAP_TICKS: f32 = 30.0;

/// Ticks a tab or button with a new recipe squeezes (`animationTime = 15.0F`).
const SQUEEZE_TICKS: f32 = 15.0;

/// `1 + 0.1 sin(animationTime / 15 * PI)`, counted down from
/// [`SQUEEZE_TICKS`] by the frame time; `None` once it is over.
fn squeeze(started: Option<std::time::Instant>) -> Option<f32> {
    let elapsed = started?.elapsed().as_secs_f32() * 20.0;
    squeeze_at(elapsed)
}

fn squeeze_at(elapsed_ticks: f32) -> Option<f32> {
    let left = SQUEEZE_TICKS - elapsed_ticks;
    (left > 0.0).then(|| 1.0 + 0.1 * (left / SQUEEZE_TICKS * PI).sin())
}

/// `rect` scaled by `(sx, sy)` about `pivot`, as the squeeze's
/// `translate(pivot) scale translate(-pivot)`.
fn squeezed(
    (x, y, w, h): (f32, f32, f32, f32),
    (px, py): (f32, f32),
    (sx, sy): (f32, f32),
) -> (f32, f32, f32, f32) {
    (px + (x - px) * sx, py + (y - py) * sy, w * sx, h * sy)
}

/// What a menu shows as ghost items.
#[derive(Clone)]
pub enum Ghost {
    /// A recipe, as the recipe book places it (`fillGhostRecipe`).
    Recipe(RecipeDisplay),
    /// A client mod's stacks by menu slot, each cycling like the book's.
    Slots(Vec<(usize, Vec<ItemStack>)>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecipeAction {
    /// `ServerboundPlaceRecipePacket`.
    Place {
        container: i32,
        recipe: i32,
        max: bool,
    },
    /// `ServerboundRecipeBookChangeSettingsPacket`.
    Settings {
        book: i32,
        open: bool,
        filtering: bool,
    },
    /// `ServerboundRecipeBookSeenRecipePacket`.
    Seen(i32),
    /// A crafting slot was clicked: the ghost recipe goes (`slotClicked`).
    ClearGhost,
    /// A recipe the server does not know (a mod's): only its ghost shows.
    ShowGhost {
        container: i32,
        display: melon_world::recipes::RecipeDisplay,
    },
}

/// A button of the book went down: its sound first.
fn click(mut actions: Vec<OverlayAction>) -> Vec<OverlayAction> {
    actions.insert(0, OverlayAction::Sound(super::CLICK));
    actions
}

/// Which book the panel shows, by the registry ([`BOOK_TYPES`]), and its
/// menu's grid.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    book: BookType,
    info: &'static BookTypeInfo,
    grid: usize,
}

impl PartialEq for Mode {
    fn eq(&self, other: &Self) -> bool {
        self.book == other.book && self.grid == other.grid
    }
}

impl Eq for Mode {}

impl Mode {
    /// `book` beside its menu; `None` if it isn't registered.
    #[must_use]
    pub fn new(book: BookType) -> Option<Self> {
        let info = book.info()?;
        Some(Self {
            book,
            info,
            grid: info.grid,
        })
    }

    /// The inventory's crafting book, on its 2x2 grid (`InventoryMenu`).
    pub(crate) fn inventory() -> Self {
        let book = Self::new(BookType::CRAFTING).expect("vanilla's books are always registered");
        Self { grid: 2, ..book }
    }

    pub(crate) fn for_kind(kind: melon_world::inventory::ContainerKind) -> Option<Self> {
        Self::new(BookType::for_menu(kind)?)
    }

    fn book(self) -> BookType {
        self.book
    }

    /// The menu slot the ghost recipe's result goes into.
    fn result_slot(self) -> usize {
        self.info.result_slot
    }

    /// The menu slot of a recipe's input `index` (as [`RecipeDisplay::ghost_slots`] counts).
    fn input_slot(self, index: usize) -> usize {
        self.info.first_input + index
    }

    /// The button that opens the book, `x` relative to the menu panel
    /// (`getRecipeBookButtonPosition`: `this.height / 2` in whole pixels).
    pub(crate) fn toggle_at(self, inventory: bool, height: f32) -> (f32, f32) {
        let middle = (height / 2.0).floor();
        if inventory {
            (104.0, middle - 22.0)
        } else {
            (self.info.toggle_x, middle - 49.0)
        }
    }

    /// `canDisplay`: the book lists the display's placement and it fits the grid.
    fn can_display(self, display: &RecipeDisplay) -> bool {
        display.placement() == Some(self.info.placement) && display.fits(self.grid)
    }

    /// `ServerboundRecipeBookChangeSettingsPacket`, for a book the server knows.
    fn settings(self, open: bool, filtering: bool) -> Option<OverlayAction> {
        let book = i32::from(self.info.wire?);
        Some(OverlayAction::Recipe(RecipeAction::Settings {
            book,
            open,
            filtering,
        }))
    }
}

/// The sprites of the book.
pub struct RecipeBookSprites {
    background: TextureId,
    button: GuiSprite,
    button_highlighted: GuiSprite,
    pub(crate) tab: GuiSprite,
    pub(crate) tab_selected: GuiSprite,
    /// Each book's filter button ([`BookTypeInfo::filter_sprites`]): enabled,
    /// disabled, enabled highlighted, disabled highlighted.
    filter: Vec<(&'static str, [GuiSprite; 4])>,
    pub(crate) page_forward: [GuiSprite; 2],
    pub(crate) page_backward: [GuiSprite; 2],
    /// Craftable, many craftable, uncraftable, many uncraftable.
    pub(crate) slot: [GuiSprite; 4],
    /// The search field's border (`EditBox`), unfocused and focused.
    pub(crate) text_field: [GuiSprite; 2],
    /// The alternatives' popup (`OverlayRecipeComponent`).
    pub(crate) overlay: GuiSprite,
    /// Its buttons by [`BookTypeInfo::overlay_sprites`]: enabled, enabled
    /// highlighted, disabled, disabled highlighted.
    overlay_button: Vec<(&'static str, [GuiSprite; 4])>,
}

impl RecipeBookSprites {
    /// The recipe book's sprites, uploaded; a filter and popup button set for
    /// every registered book.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded; a missing
    /// set of a book the server doesn't know is left out instead.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut filter = Vec::new();
        let mut overlay_button = Vec::new();
        for book in BOOK_TYPES.entries() {
            let mut set = |names: [String; 4]| -> anyhow::Result<[GuiSprite; 4]> {
                let mut sprite = |name: &str| {
                    GuiSprite::load(
                        renderer,
                        assets,
                        &format!("minecraft:gui/sprites/recipe_book/{name}.png"),
                    )
                };
                Ok([
                    sprite(&names[0])?,
                    sprite(&names[1])?,
                    sprite(&names[2])?,
                    sprite(&names[3])?,
                ])
            };
            let prefix = book.filter_sprites;
            if !filter.iter().any(|(p, _)| *p == prefix) {
                let loaded = set([
                    format!("{prefix}filter_enabled"),
                    format!("{prefix}filter_disabled"),
                    format!("{prefix}filter_enabled_highlighted"),
                    format!("{prefix}filter_disabled_highlighted"),
                ]);
                match loaded {
                    Ok(sprites) => filter.push((prefix, sprites)),
                    Err(e) if book.wire.is_some() => return Err(e),
                    Err(_) => {}
                }
            }
            let name = book.overlay_sprites;
            if !overlay_button.iter().any(|(n, _)| *n == name) {
                let loaded = set([
                    format!("{name}_overlay"),
                    format!("{name}_overlay_highlighted"),
                    format!("{name}_overlay_disabled"),
                    format!("{name}_overlay_disabled_highlighted"),
                ]);
                match loaded {
                    Ok(sprites) => overlay_button.push((name, sprites)),
                    Err(e) if book.wire.is_some() => return Err(e),
                    Err(_) => {}
                }
            }
        }
        let background = renderer.asset_texture(assets, "minecraft:gui/recipe_book.png")?;
        let mut widget = |name: &str| {
            GuiSprite::load(
                renderer,
                assets,
                &format!("minecraft:gui/sprites/widget/{name}.png"),
            )
        };
        let text_field = [widget("text_field")?, widget("text_field_highlighted")?];
        let mut sprite = |name: &str| {
            GuiSprite::load(
                renderer,
                assets,
                &format!("minecraft:gui/sprites/recipe_book/{name}.png"),
            )
        };
        Ok(Self {
            background,
            button: sprite("button")?,
            button_highlighted: sprite("button_highlighted")?,
            tab: sprite("tab")?,
            tab_selected: sprite("tab_selected")?,
            filter,
            page_forward: [sprite("page_forward")?, sprite("page_forward_highlighted")?],
            page_backward: [
                sprite("page_backward")?,
                sprite("page_backward_highlighted")?,
            ],
            slot: [
                sprite("slot_craftable")?,
                sprite("slot_many_craftable")?,
                sprite("slot_uncraftable")?,
                sprite("slot_many_uncraftable")?,
            ],
            text_field,
            overlay: sprite("overlay_recipe")?,
            overlay_button,
        })
    }

    /// A book's filter button sprites; the first book's when its own are missing.
    fn filter(&self, book: &BookTypeInfo) -> Option<&[GuiSprite; 4]> {
        let found = self.filter.iter().find(|(p, _)| *p == book.filter_sprites);
        found.or(self.filter.first()).map(|(_, s)| s)
    }

    /// A book's popup button sprites; the first book's when its own are missing.
    fn overlay_button(&self, book: &BookTypeInfo) -> Option<&[GuiSprite; 4]> {
        let found = self
            .overlay_button
            .iter()
            .find(|(n, _)| *n == book.overlay_sprites);
        found.or(self.overlay_button.first()).map(|(_, s)| s)
    }
}

/// One button of the page: recipes that share it.
struct Cell {
    /// What it cycles through.
    recipes: Vec<(RecipeId, Vec<ItemStack>)>,
    craftable: bool,
    /// Its popup's buttons: the craftable recipes, then (not filtering)
    /// the others (`OverlayRecipeComponent.init`).
    alternatives: Vec<Alternative>,
}

/// One button of the popup (`OverlayRecipeButton`).
struct Alternative {
    id: RecipeId,
    craftable: bool,
    /// The inputs on its 3x3 mini grid ([`RecipeDisplay::mini_grid`]).
    grid: Vec<((usize, usize), Vec<ItemStack>)>,
}

/// Where a popup sits and how its buttons are laid out.
struct PopupLayout {
    x: f32,
    y: f32,
    /// Buttons a row (`MAX_ROW` or `MAX_ROW_LARGE`).
    per_row: usize,
    count: usize,
}

impl PopupLayout {
    /// The background, 4 pixels of border round the buttons.
    fn rect(&self) -> (f32, f32, f32, f32) {
        let columns = self.count.min(self.per_row).nearest_as::<f32>();
        let rows = self.count.div_ceil(self.per_row).nearest_as::<f32>();
        (self.x, self.y, columns * BUTTON + 8.0, rows * BUTTON + 8.0)
    }

    /// Button `i`, 24 square.
    fn button(&self, i: usize) -> (f32, f32) {
        (
            self.x + 4.0 + BUTTON * (i % self.per_row).nearest_as::<f32>(),
            self.y + 5.0 + BUTTON * (i / self.per_row).nearest_as::<f32>(),
        )
    }
}

/// Nodes numbered in the order of `rects`.
fn nodes_of(rects: Vec<((f32, f32, f32, f32), GroupHint)>) -> Vec<Node<usize>> {
    rects
        .into_iter()
        .enumerate()
        .map(|(i, ((x, y, w, h), group))| Node::new(i, Rect::new(x, y, w, h), group))
        .collect()
}

/// `OverlayRecipeButton`'s size.
const POPUP_BUTTON: f32 = 24.0;

/// `RecipeButton.allRecipesHaveSameResultDisplay`.
fn same_result(cell: &Cell) -> bool {
    let mut stacks = cell.recipes.iter().flat_map(|(_, stacks)| stacks);
    let Some(first) = stacks.next() else {
        return true;
    };
    stacks.all(|other| first.are_items_and_components_equal(other))
}

struct TabView {
    tab: Tab,
    icons: Vec<ItemStack>,
    visible: bool,
    /// When it began to squeeze (`RecipeBookTabButton.startAnimation`).
    squeeze_from: Option<std::time::Instant>,
}

pub(crate) struct RecipeBookPanel {
    mode: Mode,
    /// The inventory's book sits at its own button.
    inventory: bool,
    visible: bool,
    tabs: Vec<TabView>,
    tab: usize,
    page: usize,
    search: TextInput,
    focused: bool,
    cells: Vec<Cell>,
    /// Ticks, for cycling what a button shows.
    time: f32,
    cursor: (f32, f32),
    size: (f32, f32),
    /// What the cells were built from.
    built: Option<(u64, Stock, usize, String)>,
    last_placed: Option<RecipeId>,
    /// The recipe last placed by a click, placed again by Enter or Space
    /// (`lastRecipe`).
    last_recipe: Option<RecipeId>,
    /// The cell whose alternatives are listed.
    popup: Option<usize>,
    shown: Vec<melon_world::item_model::KeyedStack>,
    /// When each button of the page began to squeeze: it showed a new
    /// recipe (`RecipeButton.init`).
    button_squeeze: [Option<std::time::Instant>; PER_PAGE],
    /// The book revision the tabs were last checked for new recipes at
    /// (`updateTabs` on opening and on `recipesUpdated`); `None` while closed.
    tabs_checked: Option<u64>,
}

impl RecipeBookPanel {
    pub(crate) fn new(mode: Mode, inventory: bool) -> Self {
        let tabs = Self::tabs_of(mode)
            .into_iter()
            .map(|(tab, icons)| TabView {
                tab,
                icons,
                visible: true,
                squeeze_from: None,
            })
            .collect();
        Self {
            mode,
            inventory,
            visible: false,
            tabs,
            tab: 0,
            page: 0,
            search: TextInput::new(50),
            focused: false,
            cells: Vec::new(),
            time: 0.0,
            cursor: (0.0, 0.0),
            size: (0.0, 0.0),
            built: None,
            last_placed: None,
            last_recipe: None,
            popup: None,
            shown: Vec::new(),
            button_squeeze: [None; PER_PAGE],
            tabs_checked: None,
        }
    }

    pub(crate) fn mode(&self) -> Mode {
        self.mode
    }

    /// The tabs and their icons (`RecipeBookComponent.TabInfo`), as
    /// registered; a book without any gets its search tab.
    fn tabs_of(mode: Mode) -> Vec<(Tab, Vec<ItemStack>)> {
        let mut tabs: Vec<(Tab, Vec<ItemStack>)> = mode
            .book()
            .tabs()
            .into_iter()
            .map(|t| {
                (
                    t.tab,
                    t.icons.iter().map(|i| ItemStack::new(1, i)).collect(),
                )
            })
            .collect();
        if tabs.is_empty() {
            tabs.push((
                Tab::Search(mode.book()),
                vec![ItemStack::new(1, &Item::COMPASS)],
            ));
        }
        tabs
    }

    #[cfg(test)]
    pub(crate) fn visible(&self) -> bool {
        self.visible
    }

    /// `rect` grown by the open book and its tabs, unless it covers the menu.
    pub(crate) fn with_menu(&self, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
        if !self.visible {
            return [left, top, right, bottom];
        }
        let (x, y) = self.origin();
        [
            left.min(x - 30.0),
            top.min(y),
            right.max(x + WIDTH),
            bottom.max(y + HEIGHT),
        ]
    }

    /// [`Self::covers_menu`] on the screen it was laid out for.
    pub(crate) fn covers(&self) -> bool {
        self.covers_menu(self.size.0)
    }

    /// The search field on screen, while the book is open.
    pub(crate) fn search_rect(&self) -> Option<crate::widgets::Rect> {
        let (xo, yo) = self.origin();
        (self.visible && self.popup.is_none())
            .then(|| crate::widgets::Rect::new(xo + SEARCH.0, yo + SEARCH.1, SEARCH.2, SEARCH.3))
    }

    /// The search field has the keys.
    pub(crate) fn typing(&self) -> bool {
        self.visible && self.focused
    }

    /// Where the menu's left edge is (`updateScreenPosition`).
    pub(crate) fn menu_left(&self, width: f32, image_width: f32) -> f32 {
        if self.visible && !Self::too_narrow(width) {
            (177.0 + ((width - image_width - 200.0) / 2.0).floor()).floor()
        } else {
            ((width - image_width) / 2.0).floor()
        }
    }

    fn too_narrow(width: f32) -> bool {
        width < 379.0
    }

    /// The open book over a screen too narrow for both
    /// (`AbstractRecipeBookScreen`'s `widthTooNarrow`): the menu shows only
    /// its background, and its slots, labels and the toggle take no mouse.
    pub(crate) fn covers_menu(&self, width: f32) -> bool {
        self.visible && Self::too_narrow(width)
    }

    fn origin(&self) -> (f32, f32) {
        let offset = if Self::too_narrow(self.size.0) {
            0.0
        } else {
            OFFSET_X
        };
        (
            ((self.size.0 - WIDTH) / 2.0).floor() - offset,
            ((self.size.1 - HEIGHT) / 2.0).floor(),
        )
    }

    fn toggle_rect(&self, layout: &MenuLayout) -> (f32, f32, f32, f32) {
        let (x, y) = self.mode.toggle_at(self.inventory, self.size.1);
        (layout.left() + x, y, 20.0, 18.0)
    }

    fn filtering(&self, book: &RecipeBook) -> bool {
        book.settings().get(self.mode.book()).filtering
    }

    fn selected_tab(&self) -> Tab {
        self.tabs[self.tab.min(self.tabs.len() - 1)].tab
    }

    /// Follows the server's settings and rebuilds the buttons when what they show changed.
    pub(crate) fn tick(
        &mut self,
        book: &mut RecipeBook,
        stock: Stock,
        size: (f32, f32),
        lang: &melon_assets::i18n::Lang,
    ) -> Vec<OverlayAction> {
        self.size = size;
        self.time += 1.0;
        let open = book.settings().get(self.mode.book()).open;
        if open != self.visible {
            self.visible = open;
            if !open {
                self.popup = None;
                self.focused = false;
            }
        }
        if !self.visible {
            self.tabs_checked = None;
            return Vec::new();
        }
        let key = (
            book.revision(),
            stock,
            self.tab * 2 + usize::from(self.filtering(book)),
            self.search.value(),
        );
        if self.built.as_ref() != Some(&key) {
            self.rebuild(book, &key.1, &key.3, lang);
        }
        // Before the page marks its recipes seen, as `updateTabs` runs
        // before `updateCollections`.
        if self.tabs_checked != Some(key.0) {
            self.tabs_checked = Some(key.0);
            self.start_tab_squeezes(book, &key.1);
        }
        self.built = Some(key);
        let mut seen = Vec::new();
        let first = self.page * PER_PAGE;
        let now = std::time::Instant::now();
        for (slot, cell) in self.cells.iter().skip(first).take(PER_PAGE).enumerate() {
            let mut shown_new = false;
            for (id, _) in &cell.recipes {
                if book.will_highlight(*id) {
                    book.remove_highlight(*id);
                    shown_new = true;
                    if !id.is_local() {
                        seen.push(OverlayAction::Recipe(RecipeAction::Seen(id.0)));
                    }
                }
            }
            if shown_new {
                self.button_squeeze[slot] = Some(now);
            }
        }
        seen
    }

    /// `RecipeBookTabButton.startAnimation` for every shown tab but the
    /// search: one with a new recipe of those it would list squeezes.
    fn start_tab_squeezes(&mut self, book: &RecipeBook, stock: &Stock) {
        let filtering = self.filtering(book);
        let mode = self.mode;
        let now = std::time::Instant::now();
        for view in &mut self.tabs {
            if !view.visible || matches!(view.tab, Tab::Search(_)) {
                continue;
            }
            let new = book.collections(view.tab).any(|c| {
                c.entries.iter().filter_map(|id| book.get(*id)).any(|e| {
                    mode.can_display(&e.display)
                        && (!filtering
                            || e.requirements.as_ref().is_some_and(|r| stock.can_craft(r)))
                        && book.will_highlight(e.id)
                })
            });
            if new {
                view.squeeze_from = Some(now);
            }
        }
    }

    fn rebuild(
        &mut self,
        book: &RecipeBook,
        stock: &Stock,
        search: &str,
        lang: &melon_assets::i18n::Lang,
    ) {
        let filtering = self.filtering(book);
        let mode = self.mode;
        for view in &mut self.tabs {
            view.visible = matches!(view.tab, Tab::Search(_))
                || book.collections(view.tab).any(|c| {
                    c.entries
                        .iter()
                        .filter_map(|id| book.get(*id))
                        .any(|e| mode.can_display(&e.display))
                });
        }
        if !self.tabs[self.tab.min(self.tabs.len() - 1)].visible {
            self.tab = 0;
        }
        let needle = search.to_lowercase();
        let index = crate::item_index::current();
        let mut cells = Vec::new();
        for collection in book.collections(self.selected_tab()) {
            let shown: Vec<_> = collection
                .entries
                .iter()
                .filter_map(|id| book.get(*id))
                .filter(|e| mode.can_display(&e.display))
                .collect();
            if shown.is_empty() {
                continue;
            }
            let craftable_ids: Vec<RecipeId> = shown
                .iter()
                .filter(|e| e.requirements.as_ref().is_some_and(|r| stock.can_craft(r)))
                .map(|e| e.id)
                .collect();
            if filtering && craftable_ids.is_empty() {
                continue;
            }
            let recipes: Vec<_> = shown
                .iter()
                .filter(|e| !filtering || craftable_ids.contains(&e.id))
                .map(|e| (e.id, e.display.result().stacks()))
                .collect();
            // `SessionSearchTrees.updateRecipes`: every recipe's results count.
            if !needle.is_empty()
                && !collection
                    .entries
                    .iter()
                    .filter_map(|id| book.get(*id))
                    .flat_map(|e| e.display.result().stacks())
                    .any(|s| index.vanilla_stack_match(lang, &s, &needle))
            {
                continue;
            }
            let alternative = |e: &melon_world::recipes::book::Entry, craftable| Alternative {
                id: e.id,
                craftable,
                grid: e
                    .display
                    .mini_grid()
                    .into_iter()
                    .map(|(at, slot)| (at, slot.stacks()))
                    .collect(),
            };
            let (can, cannot): (Vec<_>, Vec<_>) = shown
                .iter()
                .copied()
                .partition(|e| craftable_ids.contains(&e.id));
            let mut alternatives: Vec<Alternative> =
                can.into_iter().map(|e| alternative(e, true)).collect();
            if !filtering {
                alternatives.extend(cannot.into_iter().map(|e| alternative(e, false)));
            }
            cells.push(Cell {
                craftable: !craftable_ids.is_empty(),
                recipes,
                alternatives,
            });
        }
        self.cells = cells;
        let pages = self.cells.len().div_ceil(PER_PAGE).max(1);
        self.page = self.page.min(pages - 1);
        self.refresh_shown();
    }

    /// The stacks the buttons and tabs show, for baking their icons.
    fn refresh_shown(&mut self) {
        self.shown.clear();
        self.shown.extend(
            self.tabs
                .iter()
                .flat_map(|t| t.icons.iter().cloned().map(Into::into)),
        );
        for cell in self.cells.iter().skip(self.page * PER_PAGE).take(PER_PAGE) {
            for (_, stacks) in &cell.recipes {
                self.shown.extend(stacks.iter().cloned().map(Into::into));
            }
        }
        if let Some(cell) = self.popup.and_then(|cell| self.cells.get(cell)) {
            for alternative in &cell.alternatives {
                for (_, stacks) in &alternative.grid {
                    self.shown.extend(stacks.iter().cloned().map(Into::into));
                }
            }
        }
    }

    pub(crate) fn shown_stacks(&self) -> &[melon_world::item_model::KeyedStack] {
        &self.shown
    }

    /// The stack a cell shows now.
    fn current(&self, cell: &Cell) -> Option<(RecipeId, ItemStack)> {
        let step = (self.time / SWAP_TICKS).saturating_as::<usize>();
        let n = cell.recipes.len();
        let (id, stacks) = cell.recipes.get(step % n.max(1))?;
        let stack = stacks.get((step / n.max(1)) % stacks.len().max(1))?;
        Some((*id, stack.clone()))
    }

    fn cell_pos(&self, i: usize) -> (f32, f32) {
        let (xo, yo) = self.origin();
        (
            xo + 11.0 + BUTTON * (i % 5).nearest_as::<f32>(),
            yo + 31.0 + BUTTON * (i / 5).nearest_as::<f32>(),
        )
    }

    fn tab_pos(&self, slot: usize) -> (f32, f32) {
        let (xo, yo) = self.origin();
        (xo - 30.0, yo + 3.0 + TAB_H * slot.nearest_as::<f32>())
    }

    fn pages(&self) -> usize {
        self.cells.len().div_ceil(PER_PAGE).max(1)
    }

    pub(crate) fn mouse_moved(&mut self, x: f32, y: f32) {
        self.cursor = (x, y);
    }

    /// A press: the toggle button, then (while visible) the book. `Some`
    pub(crate) fn press(
        &mut self,
        button: MouseButtonKind,
        book: &mut RecipeBook,
        layout: &MenuLayout,
        container: i32,
        shift: bool,
    ) -> Option<Vec<OverlayAction>> {
        let (mx, my) = self.cursor;
        let inside =
            |(x, y, w, h): (f32, f32, f32, f32)| mx >= x && my >= y && mx < x + w && my < y + h;
        let toggle = self.toggle_rect(layout);
        if !self.covers_menu(self.size.0) && inside(toggle) {
            if button != MouseButtonKind::Left {
                return Some(Vec::new());
            }
            let action = self.set_open(book, !self.visible);
            return Some(click(action.into_iter().collect()));
        }
        if !self.visible {
            return None;
        }
        let (xo, yo) = self.origin();
        if let Some(cell) = self.popup.take() {
            if let Some(id) = self.popup_hit(cell) {
                return Some(click(self.place_clicked(book, id, container, shift)));
            }
            return Some(Vec::new());
        }
        let on_panel = mx >= xo && my >= yo && mx < xo + WIDTH && my < yo + HEIGHT;
        let mut slot = 0;
        for i in 0..self.tabs.len() {
            if !self.tabs[i].visible {
                continue;
            }
            let (x, y) = self.tab_pos(slot);
            slot += 1;
            if inside((x, y, TAB_W, TAB_H)) {
                if i != self.tab {
                    self.tab = i;
                    self.page = 0;
                    self.built = None;
                }
                return Some(click(Vec::new()));
            }
        }
        if !on_panel {
            self.focused = false;
            return None;
        }
        // The box, or the magnifier left of it (`magnifierIconPlacement`).
        let search_right = SEARCH.0 + SEARCH.2;
        if inside((xo + 8.0, yo + SEARCH.1, search_right - 8.0, SEARCH.3)) {
            if !self.focused {
                self.search.restart_blink();
            }
            self.focused = true;
            self.search.click(mx - (xo + SEARCH_TEXT.0), shift);
            return Some(Vec::new());
        }
        self.focused = false;
        if inside((xo + 110.0, yo + 12.0, 26.0, 16.0)) {
            let filtering = !self.filtering(book);
            let open = self.visible;
            book.set_book(self.mode.book(), open, filtering);
            self.built = None;
            return Some(click(
                self.mode.settings(open, filtering).into_iter().collect(),
            ));
        }
        let pages = self.pages();
        if self.page + 1 < pages && inside((xo + 93.0, yo + 137.0, 12.0, 17.0)) {
            self.page += 1;
            self.refresh_shown();
            return Some(click(Vec::new()));
        }
        if self.page > 0 && inside((xo + 38.0, yo + 137.0, 12.0, 17.0)) {
            self.page -= 1;
            self.refresh_shown();
            return Some(click(Vec::new()));
        }
        for i in 0..PER_PAGE {
            let Some(cell) = self.cells.get(self.page * PER_PAGE + i) else {
                break;
            };
            let (x, y) = self.cell_pos(i);
            if !inside((x, y, BUTTON, BUTTON)) {
                continue;
            }
            return Some(click(match button {
                MouseButtonKind::Left => match self.current(cell) {
                    Some((id, _)) => self.place_clicked(book, id, container, shift),
                    None => Vec::new(),
                },
                MouseButtonKind::Right if cell.recipes.len() > 1 => {
                    self.popup = Some(self.page * PER_PAGE + i);
                    self.refresh_shown();
                    Vec::new()
                }
                _ => Vec::new(),
            }));
        }
        Some(Vec::new())
    }

    /// What the keys can focus of the book, on screen (26.4 leaves the book out;
    /// Melon's navigation takes it in): the toggle beside the menu
    /// (`AFTER_RESULT_TAB_GROUP`), and while open its tabs, search box and filter,
    /// recipes and page arrows, each a stop of the recipe book's group; an open popup
    /// of alternatives alone.
    pub(crate) fn nav_nodes(&self, layout: &MenuLayout) -> Vec<Node<usize>> {
        let mut rects: Vec<((f32, f32, f32, f32), GroupHint)> = Vec::new();
        let part = |part| GroupHint::Role {
            role: Role::RecipeBook,
            part,
        };
        if let Some(cell) = self.popup {
            if let Some(popup) = self.popup_layout(cell) {
                for i in 0..popup.count {
                    let (x, y) = popup.button(i);
                    rects.push(((x, y, POPUP_BUTTON, POPUP_BUTTON), part(0)));
                }
            }
            return nodes_of(rects);
        }
        if !self.covers_menu(self.size.0) {
            rects.push((self.toggle_rect(layout), GroupHint::role(Role::AfterResult)));
        }
        if !self.visible {
            return nodes_of(rects);
        }
        let (xo, yo) = self.origin();
        let shown_tabs = self.tabs.iter().filter(|tab| tab.visible).count();
        for slot in 0..shown_tabs {
            let (x, y) = self.tab_pos(slot);
            rects.push(((x, y, TAB_W, TAB_H), part(0)));
        }
        let search_right = SEARCH.0 + SEARCH.2;
        rects.push((
            (xo + 8.0, yo + SEARCH.1, search_right - 8.0, SEARCH.3),
            part(1),
        ));
        rects.push(((xo + 110.0, yo + 12.0, 26.0, 16.0), part(1)));
        let on_page = self
            .cells
            .len()
            .saturating_sub(self.page * PER_PAGE)
            .min(PER_PAGE);
        for i in 0..on_page {
            let (x, y) = self.cell_pos(i);
            rects.push(((x, y, BUTTON, BUTTON), part(2)));
        }
        if self.page > 0 {
            rects.push(((xo + 38.0, yo + 137.0, 12.0, 17.0), part(3)));
        }
        if self.page + 1 < self.pages() {
            rects.push(((xo + 93.0, yo + 137.0, 12.0, 17.0), part(3)));
        }
        nodes_of(rects)
    }

    fn set_open(&mut self, book: &mut RecipeBook, open: bool) -> Option<OverlayAction> {
        let filtering = self.filtering(book);
        book.set_book(self.mode.book(), open, filtering);
        self.visible = open;
        self.built = None;
        if !open {
            self.popup = None;
            self.focused = false;
        }
        self.mode.settings(open, filtering)
    }

    /// [`Self::place`] from a click, remembered for Enter and Space.
    fn place_clicked(
        &mut self,
        book: &RecipeBook,
        id: RecipeId,
        container: i32,
        max: bool,
    ) -> Vec<OverlayAction> {
        let actions = self.place(book, id, container, max);
        if !actions.is_empty() {
            self.last_recipe = Some(id);
        }
        actions
    }

    /// `slotClicked`: a click on a crafting slot drops the ghost recipe
    /// and lets the last recipe be placed again.
    pub(crate) fn slot_clicked(
        &mut self,
        slots: impl IntoIterator<Item = usize>,
    ) -> Option<OverlayAction> {
        let grid = self.mode.grid * self.mode.grid;
        let crafting = |slot: usize| {
            slot == self.mode.result_slot() || (0..grid).any(|i| self.mode.input_slot(i) == slot)
        };
        if !slots.into_iter().any(crafting) {
            return None;
        }
        self.last_placed = None;
        self.built = None;
        Some(OverlayAction::Recipe(RecipeAction::ClearGhost))
    }

    /// `keyPressed`: the chat key focuses the search box (its letter not
    /// typed), Enter or Space places the last clicked recipe again.
    pub(crate) fn key(
        &mut self,
        book: &RecipeBook,
        bind: Option<&melon_settings::input::InputBind>,
        chat: &melon_settings::input::InputBind,
        container: i32,
        shift: bool,
    ) -> Option<Vec<OverlayAction>> {
        let bind = bind?;
        if !self.visible || self.focused {
            return None;
        }
        if bind == chat {
            self.focused = true;
            self.search.restart_blink();
            return Some(Vec::new());
        }
        let selection = matches!(
            bind.name(),
            "key.keyboard.enter" | "key.keyboard.space" | "key.keyboard.keypad.enter"
        );
        let last = self.last_recipe.filter(|_| selection)?;
        Some(click(self.place(book, last, container, shift)))
    }

    /// `tryPlaceRecipe`: not the same uncraftable recipe twice in a row.
    /// The server can't place a mod's recipe: it only shows as a ghost.
    fn place(
        &mut self,
        book: &RecipeBook,
        id: RecipeId,
        container: i32,
        max: bool,
    ) -> Vec<OverlayAction> {
        let craftable = self
            .cells
            .iter()
            .any(|c| c.craftable && c.recipes.iter().any(|(r, _)| *r == id));
        if !craftable && self.last_placed == Some(id) {
            return Vec::new();
        }
        if id.is_local() {
            self.last_placed = Some(id);
            return book
                .get(id)
                .map(|entry| {
                    OverlayAction::Recipe(RecipeAction::ShowGhost {
                        container,
                        display: entry.display.clone(),
                    })
                })
                .into_iter()
                .collect();
        }
        self.last_placed = Some(id);
        vec![OverlayAction::Recipe(RecipeAction::Place {
            container,
            recipe: id.0,
            max,
        })]
    }

    /// `OverlayRecipeComponent.init`: from the button clicked, moved back
    /// whole buttons to stay within 50 pixels right of and below the book's
    /// middle, and no more than 100 above it.
    fn popup_layout(&self, cell: usize) -> Option<PopupLayout> {
        let count = self.cells.get(cell)?.alternatives.len();
        let per_row = if count <= 16 { 4 } else { 5 };
        let rows = count.div_ceil(per_row).nearest_as::<f32>();
        let (mut x, mut y) = self.cell_pos(cell.checked_sub(self.page * PER_PAGE)?);
        let (xo, yo) = self.origin();
        // `xo + imageWidth / 2`, `yo + 13 + imageHeight / 2` in whole pixels.
        let (center_x, center_y) = (xo + (WIDTH / 2.0).floor(), yo + 13.0 + HEIGHT / 2.0);
        let right = x + count.min(per_row).nearest_as::<f32>() * BUTTON;
        if right > center_x + 50.0 {
            x -= BUTTON * ((right - (center_x + 50.0)) / BUTTON).trunc();
        }
        let bottom = y + rows * BUTTON;
        if bottom > center_y + 50.0 {
            y -= BUTTON * ((bottom - (center_y + 50.0)) / BUTTON).ceil();
        }
        if y < center_y - 100.0 {
            y -= BUTTON * ((y - (center_y - 100.0)) / BUTTON).ceil();
        }
        Some(PopupLayout {
            x,
            y,
            per_row,
            count,
        })
    }

    /// The popup button under the mouse.
    fn popup_button_at(&self, cell: usize) -> Option<usize> {
        let layout = self.popup_layout(cell)?;
        let (mx, my) = self.cursor;
        (0..layout.count).find(|&i| {
            let (x, y) = layout.button(i);
            mx >= x && my >= y && mx < x + POPUP_BUTTON && my < y + POPUP_BUTTON
        })
    }

    fn popup_hit(&self, cell: usize) -> Option<RecipeId> {
        let i = self.popup_button_at(cell)?;
        Some(self.cells.get(cell)?.alternatives.get(i)?.id)
    }

    /// Typing into the search field; `true` when it took the keys.
    pub(crate) fn text(&mut self, events: &[TextEvent]) -> bool {
        if !self.visible || !self.focused {
            return false;
        }
        for event in events {
            self.search.handle(event);
        }
        true
    }

    /// Escape: closes the popup, then leaves the field; `true` if it did.
    pub(crate) fn escape(&mut self) -> bool {
        if self.popup.take().is_some() {
            return true;
        }
        std::mem::take(&mut self.focused)
    }

    /// The tabs down the book's side, the selected one out front.
    fn draw_tabs(&self, ui: &mut OverlayDraw, sprites: &RecipeBookSprites) {
        let mut slot = 0;
        for (i, view) in self.tabs.iter().enumerate() {
            if !view.visible {
                continue;
            }
            let (x, y) = self.tab_pos(slot);
            slot += 1;
            // `RecipeBookTabButton`: a selected tab, sprite and icons, sits
            // 2 pixels to the left; it is still hit where it would be.
            // A tab with new recipes squeezes up and down about `(x + 8, y + 12)`.
            let scale = (1.0, squeeze(view.squeeze_from).unwrap_or(1.0));
            let pivot = (x + 8.0, y + 12.0);
            let selected = i == self.tab;
            let x = if selected { x - 2.0 } else { x };
            let tab = if selected {
                &sprites.tab_selected
            } else {
                &sprites.tab
            };
            let (tx, ty, tw, th) = squeezed((x, y, TAB_W, TAB_H), pivot, scale);
            tab.draw(ui.draw_list, tx, ty, tw, th);
            // `fakeItem`: the item alone, no count.
            let icon = |ui: &mut OverlayDraw, stack: &ItemStack, dx: f32| {
                let (ix, iy, iw, ih) = squeezed((x + dx, y + 5.0, 16.0, 16.0), pivot, scale);
                ui.painter.icon_rect(ui.draw_list, stack, ix, iy, iw, ih);
            };
            match view.icons.as_slice() {
                [only] => icon(ui, only, 9.0),
                [a, b] => {
                    icon(ui, a, 3.0);
                    icon(ui, b, 14.0);
                }
                _ => {}
            }
        }
    }

    /// This page's recipe buttons and their results.
    fn draw_cells(&self, ui: &mut OverlayDraw, sprites: &RecipeBookSprites) {
        for (i, cell) in self
            .cells
            .iter()
            .skip(self.page * PER_PAGE)
            .take(PER_PAGE)
            .enumerate()
        {
            let (x, y) = self.cell_pos(i);
            let many = cell.recipes.len() > 1;
            let frame = match (cell.craftable, many) {
                (true, false) => 0,
                (true, true) => 1,
                (false, false) => 2,
                (false, true) => 3,
            };
            // A button that showed a new recipe squeezes about `(x + 8, y + 12)`.
            let s = squeeze(self.button_squeeze[i]).unwrap_or(1.0);
            let pivot = (x + 8.0, y + 12.0);
            let (bx, by, bw, bh) = squeezed((x, y, BUTTON, BUTTON), pivot, (s, s));
            sprites.slot[frame].draw(ui.draw_list, bx, by, bw, bh);
            if let Some((_, stack)) = self.current(cell) {
                // `RecipeButton`: the item alone, no count. Several recipes
                // of one result show it twice, a pixel down-right behind and
                // a pixel up-left in front.
                let mut offset = 4.0;
                let icon = |ui: &mut OverlayDraw, offset: f32| {
                    let rect = (x + offset, y + offset, 16.0, 16.0);
                    let (ix, iy, iw, ih) = squeezed(rect, pivot, (s, s));
                    ui.painter.icon_rect(ui.draw_list, &stack, ix, iy, iw, ih);
                };
                if many && same_result(cell) {
                    icon(ui, 5.0);
                    offset = 3.0;
                }
                icon(ui, offset);
            }
        }
    }

    /// The panel, tabs, buttons and the toggle, under the slots.
    pub(crate) fn draw(
        &mut self,
        ui: &mut OverlayDraw,
        sprites: &RecipeBookSprites,
        book: &RecipeBook,
        layout: &MenuLayout,
    ) {
        self.size = ui.size;
        let toggle = self.toggle_rect(layout);
        let (mx, my) = self.cursor;
        let hovered =
            |(x, y, w, h): (f32, f32, f32, f32)| mx >= x && my >= y && mx < x + w && my < y + h;
        // Narrow, the toggle is one of the menu's widgets vanilla leaves out.
        if !self.covers_menu(self.size.0) {
            let sprite = if hovered(toggle) {
                &sprites.button_highlighted
            } else {
                &sprites.button
            };
            sprite.draw(ui.draw_list, toggle.0, toggle.1, toggle.2, toggle.3);
        }
        if !self.visible {
            return;
        }
        let (xo, yo) = self.origin();
        ui.draw_list.push_rect(
            sprites.background,
            [xo, yo, WIDTH, HEIGHT],
            [
                1.0 / 256.0,
                1.0 / 256.0,
                (1.0 + WIDTH) / 256.0,
                (1.0 + HEIGHT) / 256.0,
            ],
            [1.0; 4],
        );
        self.draw_search(ui, sprites, xo, yo);
        let filtering = self.filtering(book);
        let filter_hover = hovered((xo + 110.0, yo + 12.0, 26.0, 16.0));
        if let Some(filter) = sprites.filter(self.mode.info) {
            let frame = usize::from(!filtering) + 2 * usize::from(filter_hover);
            filter[frame].draw(ui.draw_list, xo + 110.0, yo + 12.0, 26.0, 16.0);
        }
        self.draw_tabs(ui, sprites);
        self.draw_cells(ui, sprites);
        let pages = self.pages();
        if pages > 1 {
            let text = format!("{}/{pages}", self.page + 1);
            let width = ui.painter.font.text_width(&text);
            ui.painter.font.push_text_flat(
                ui.draw_list,
                ui.painter.font_textures,
                &text,
                xo - (width / 2.0).floor() + 73.0,
                yo + 141.0,
                argb(0xFFFF_FFFF),
            );
        }
        if self.page + 1 < pages {
            let hover = usize::from(hovered((xo + 93.0, yo + 137.0, 12.0, 17.0)));
            sprites.page_forward[hover].draw(ui.draw_list, xo + 93.0, yo + 137.0, 12.0, 17.0);
        }
        if self.page > 0 {
            let hover = usize::from(hovered((xo + 38.0, yo + 137.0, 12.0, 17.0)));
            sprites.page_backward[hover].draw(ui.draw_list, xo + 38.0, yo + 137.0, 12.0, 17.0);
        }
        self.draw_popup(ui, sprites);
    }

    /// `OverlayRecipeComponent.extractRenderState`, over the page.
    fn draw_popup(&self, ui: &mut OverlayDraw, sprites: &RecipeBookSprites) {
        let Some(cell) = self.popup else {
            return;
        };
        let (Some(layout), Some(cell_data)) = (self.popup_layout(cell), self.cells.get(cell))
        else {
            return;
        };
        let (x, y, w, h) = layout.rect();
        sprites.overlay.draw(ui.draw_list, x, y, w, h);
        let hovered = self.popup_button_at(cell);
        let buttons = sprites.overlay_button(self.mode.info);
        let step = (self.time / SWAP_TICKS).saturating_as::<usize>();
        for (i, alternative) in cell_data.alternatives.iter().enumerate() {
            let (bx, by) = layout.button(i);
            let frame = 2 * usize::from(!alternative.craftable) + usize::from(hovered == Some(i));
            if let Some(buttons) = buttons {
                buttons[frame].draw(ui.draw_list, bx, by, POPUP_BUTTON, POPUP_BUTTON);
            }
            // Each input 0.375 of an item (6 pixels), on a 7 pixel pitch
            // from 2 pixels in: `translate(+2 + 3 + 7n)`, `scale`, `translate(-8)`.
            for ((gx, gy), stacks) in &alternative.grid {
                let Some(stack) = stacks.get(step % stacks.len().max(1)) else {
                    continue;
                };
                let (ix, iy) = (
                    bx + 2.0 + 7.0 * (*gx).nearest_as::<f32>(),
                    by + 2.0 + 7.0 * (*gy).nearest_as::<f32>(),
                );
                ui.painter.icon_rect(ui.draw_list, stack, ix, iy, 6.0, 6.0);
            }
        }
    }

    /// The search `EditBox`: its border, then the text kept to the box and
    /// scrolled to the cursor (`setTextColor(-1)`), or the gray italic hint.
    fn draw_search(&self, ui: &mut OverlayDraw, sprites: &RecipeBookSprites, xo: f32, yo: f32) {
        let (bx, by, bw, bh) = SEARCH;
        sprites.text_field[usize::from(self.focused)].draw(ui.draw_list, xo + bx, yo + by, bw, bh);
        let at = (xo + SEARCH_TEXT.0, yo + SEARCH_TEXT.1);
        let font = ui.painter.font;
        if self.search.is_empty() && !self.focused {
            font.push_text_italic(
                ui.draw_list,
                ui.painter.font_textures,
                ui.lang.get("gui.recipebook.search_hint"),
                at.0,
                at.1,
                argb(0xFFAA_AAAA),
            );
            return;
        }
        self.search.draw(
            ui.draw_list,
            ui.painter.glyphs(),
            at,
            bw - 8.0,
            argb(0xFFFF_FFFF),
            self.focused,
        );
    }

    /// The tooltip of the button under the mouse and the popup, over everything else.
    pub(crate) fn draw_overlay(&self, ui: &mut OverlayDraw) {
        if !self.visible {
            return;
        }
        let (mx, my) = self.cursor;
        // `RecipeBookPage.extractTooltip`: none while the popup is open.
        if self.popup.is_some() {
            return;
        }
        for (i, cell) in self
            .cells
            .iter()
            .skip(self.page * PER_PAGE)
            .take(PER_PAGE)
            .enumerate()
        {
            let (x, y) = self.cell_pos(i);
            if mx >= x && my >= y && mx < x + BUTTON && my < y + BUTTON {
                if let Some((_, stack)) = self.current(cell) {
                    let mut lines = item_slot::tooltip_lines(ui.lang, &stack);
                    if cell.recipes.len() > 1 {
                        lines.push(StyledText::plain(ui.lang.get("gui.recipebook.moreRecipes")));
                    }
                    ui.painter
                        .tooltip_lines(ui.draw_list, &lines, (mx, my), ui.size);
                }
                return;
            }
        }
        let (xo, yo) = self.origin();
        if mx >= xo + 110.0 && my >= yo + 12.0 && mx < xo + 136.0 && my < yo + 28.0 {
            let key = if self.built.as_ref().is_some_and(|b| b.2 % 2 == 1) {
                self.mode.info.filter_name
            } else {
                "gui.recipebook.toggleRecipes.all"
            };
            ui.painter.tooltip_lines(
                ui.draw_list,
                &[StyledText::plain(ui.lang.get(key))],
                (mx, my),
                ui.size,
            );
        }
    }

    /// `GhostSlots.extractRenderState`: the ghost recipe in the menu's
    /// slots, the result's red behind a bigger box (`isBiggerResultSlot`).
    pub(crate) fn draw_ghost(
        &self,
        ui: &mut OverlayDraw,
        layout: &MenuLayout,
        ghost_items: &Ghost,
    ) {
        let grid = self.mode.grid;
        let step = (self.time / SWAP_TICKS).saturating_as::<usize>();
        let mut draw = |slot: usize, stacks: Vec<ItemStack>, result: bool| {
            let Some((x, y)) = layout.slot_origin(slot) else {
                return;
            };
            let Some(stack) = stacks.get(step % stacks.len().max(1)) else {
                return;
            };
            let white = ui.painter.white;
            if result {
                ui.draw_list
                    .push_fill(white, x - 4.0, y - 4.0, 24.0, 24.0, argb(0x30FF_0000));
            } else {
                ui.draw_list
                    .push_fill(white, x, y, 16.0, 16.0, argb(0x30FF_0000));
            }
            ui.painter.icon(ui.draw_list, stack, x, y);
            ui.draw_list
                .push_fill(white, x, y, 16.0, 16.0, argb(0x30FF_FFFF));
            if result {
                ui.painter.decorations(ui.draw_list, stack, x, y, None);
            }
        };
        match ghost_items {
            Ghost::Recipe(display) => {
                draw(self.mode.result_slot(), display.result().stacks(), true);
                for (index, slot) in display.ghost_slots(grid) {
                    draw(self.mode.input_slot(index), slot.stacks(), false);
                }
            }
            Ghost::Slots(slots) => {
                for (slot, stacks) in slots {
                    draw(*slot, stacks.clone(), false);
                }
            }
        }
    }
}

/// What the inventory holds that can go into a recipe.
pub(crate) fn stock_of(
    inventory: &melon_world::inventory::Inventory,
    menu: Option<&melon_world::inventory::OpenContainer>,
    mode: Mode,
) -> Stock {
    let player = inventory.slots().get(9..45).unwrap_or(&[]);
    let grid: &[melon_world::item_model::KeyedStack] = if mode.info.grid_in_stock {
        let first = mode.info.first_input;
        let slots = first..first + mode.grid * mode.grid;
        match menu {
            Some(menu) => menu.slots.get(slots),
            None => inventory.slots().get(slots),
        }
        .unwrap_or(&[])
    } else {
        &[]
    };
    Stock::from_stacks(player.iter().chain(grid).map(|s| &**s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_assets::i18n::Lang;
    use melon_world::recipes::vanilla_display::Shapeless;
    use melon_world::recipes::{
        Category, Entry, ItemSet, RecipeDisplayImpl, SlotDisplay, SlotDisplayImpl,
    };

    fn crafting() -> Mode {
        Mode::for_kind(melon_world::inventory::ContainerKind::Crafting).expect("registered")
    }

    fn recipe(id: i32, result: &'static Item, needs: &'static Item) -> Entry {
        Entry {
            id: RecipeId(id),
            display: RecipeDisplay::new(Shapeless {
                ingredients: vec![SlotDisplay::item(needs)],
                result: SlotDisplay::item(result),
                station: SlotDisplay::empty(),
            }),
            group: None,
            category: Category::CRAFTING_MISC,
            requirements: Some(vec![ItemSet::Items(vec![needs])]),
        }
    }

    fn open_book() -> RecipeBook {
        let mut book = RecipeBook::default();
        book.add(recipe(0, &Item::STICK, &Item::OAK_PLANKS));
        book.add(recipe(1, &Item::LADDER, &Item::STICK));
        book.rebuild();
        book.set_book(BookType::CRAFTING, true, false);
        book
    }

    #[test]
    fn an_open_book_shifts_the_menu_right_unless_the_screen_is_narrow() {
        let mut panel = RecipeBookPanel::new(crafting(), false);
        assert_eq!(panel.menu_left(427.0, 176.0), 125.0);
        panel.visible = true;
        assert_eq!(panel.menu_left(427.0, 176.0), 177.0 + 25.0);
        assert_eq!(panel.menu_left(300.0, 176.0), 62.0, "too narrow: centred");
    }

    #[test]
    fn the_keys_reach_the_toggle_and_an_open_books_parts() {
        let lang = Lang::empty();
        let mut book = open_book();
        let mut panel = RecipeBookPanel::new(crafting(), false);
        let layout =
            crate::overlay::container::menu_layout(melon_world::inventory::ContainerKind::Crafting);
        let planks = Stock::from_stacks(&[ItemStack::new(4, &Item::OAK_PLANKS)]);
        panel.tick(&mut book, planks, (427.0, 240.0), &lang);
        let groups = |panel: &RecipeBookPanel| {
            panel
                .nav_nodes(&layout)
                .into_iter()
                .map(|node| node.group)
                .collect::<Vec<_>>()
        };
        let part = |part| GroupHint::Role {
            role: Role::RecipeBook,
            part,
        };
        let open = groups(&panel);
        assert_eq!(open[0], GroupHint::role(Role::AfterResult), "the toggle");
        let tabs = panel.tabs.iter().filter(|tab| tab.visible).count();
        assert_eq!(open.iter().filter(|&g| *g == part(0)).count(), tabs);
        assert_eq!(open.iter().filter(|&g| *g == part(1)).count(), 2);
        assert_eq!(
            open.iter().filter(|&g| *g == part(2)).count(),
            2,
            "a cell each"
        );
        panel.visible = false;
        assert_eq!(groups(&panel), [GroupHint::role(Role::AfterResult)]);
    }

    #[test]
    fn the_buttons_follow_the_settings_and_the_stock() {
        let lang = Lang::empty();
        let mut book = open_book();
        let mut panel = RecipeBookPanel::new(crafting(), false);
        let planks = Stock::from_stacks(&[ItemStack::new(4, &Item::OAK_PLANKS)]);
        panel.tick(&mut book, planks.clone(), (427.0, 240.0), &lang);
        assert!(panel.visible());
        assert_eq!(panel.cells.len(), 2);
        assert_eq!(
            panel.cells.iter().filter(|c| c.craftable).count(),
            1,
            "only the sticks can be made"
        );
        book.set_book(BookType::CRAFTING, true, true);
        panel.tick(&mut book, planks, (427.0, 240.0), &lang);
        assert_eq!(panel.cells.len(), 1);
        book.set_book(BookType::CRAFTING, false, true);
        panel.tick(&mut book, Stock::default(), (427.0, 240.0), &lang);
        assert!(!panel.visible());
    }

    #[test]
    fn a_click_on_a_button_places_its_recipe_and_a_new_one_is_seen_once() {
        let lang = Lang::empty();
        let mut book = open_book();
        book.add_highlight(RecipeId(0));
        let mut panel = RecipeBookPanel::new(crafting(), false);
        let planks = Stock::from_stacks(&[ItemStack::new(4, &Item::OAK_PLANKS)]);
        let seen = panel.tick(&mut book, planks, (427.0, 240.0), &lang);
        assert!(matches!(
            seen.as_slice(),
            [OverlayAction::Recipe(RecipeAction::Seen(0))]
        ));
        assert!(!book.will_highlight(RecipeId(0)));
        let mut layout =
            crate::overlay::container::menu_layout(melon_world::inventory::ContainerKind::Crafting);
        layout.place_at(panel.menu_left(427.0, 176.0), 240.0);
        let (x, y) = panel.cell_pos(0);
        panel.mouse_moved(x + 3.0, y + 3.0);
        let actions = panel
            .press(MouseButtonKind::Left, &mut book, &layout, 7, true)
            .expect("the book took the click");
        assert!(matches!(
            actions.as_slice(),
            [
                OverlayAction::Sound(_),
                OverlayAction::Recipe(RecipeAction::Place {
                    container: 7,
                    max: true,
                    ..
                })
            ]
        ));
        panel.mouse_moved(layout.left() + 100.0, 120.0);
        assert!(
            panel
                .press(MouseButtonKind::Left, &mut book, &layout, 7, false)
                .is_none()
        );
    }

    #[test]
    fn a_squeeze_swells_by_a_tenth_and_ends_after_15_ticks() {
        assert_eq!(squeeze_at(0.0), Some(1.0 + 0.1 * PI.sin()));
        let middle = squeeze_at(7.5).expect("running");
        assert!((middle - 1.1).abs() < 1e-6, "{middle}");
        assert_eq!(squeeze_at(15.0), None);
        assert_eq!(squeeze_at(20.0), None);
        // About the pivot: a 25 square at (10, 10), pivot (18, 22), 1.1.
        let (x, y, w, h) = squeezed((10.0, 10.0, 25.0, 25.0), (18.0, 22.0), (1.1, 1.1));
        assert!((x - 9.2).abs() < 1e-4 && (y - 8.8).abs() < 1e-4);
        assert!((w - 27.5).abs() < 1e-4 && (h - 27.5).abs() < 1e-4);
    }

    #[test]
    fn a_new_recipe_squeezes_its_tab_once_and_its_button() {
        let lang = Lang::empty();
        let mut book = open_book();
        book.add_highlight(RecipeId(1));
        let mut panel = RecipeBookPanel::new(crafting(), false);
        panel.tick(&mut book, Stock::default(), (427.0, 240.0), &lang);
        let squeezing: Vec<bool> = panel
            .tabs
            .iter()
            .map(|t| t.squeeze_from.is_some())
            .collect();
        assert!(!squeezing[0], "never the search tab");
        assert!(squeezing.iter().any(|&s| s), "{squeezing:?}");
        let slot = panel
            .cells
            .iter()
            .position(|c| c.recipes.iter().any(|(id, _)| *id == RecipeId(1)))
            .expect("the ladder's button");
        assert!(panel.button_squeeze[slot].is_some());
        assert_eq!(
            panel.button_squeeze.iter().filter(|s| s.is_some()).count(),
            1
        );

        // Seen now: the next tick starts nothing new.
        for tab in &mut panel.tabs {
            tab.squeeze_from = None;
        }
        panel.tick(&mut book, Stock::default(), (427.0, 240.0), &lang);
        assert!(panel.tabs.iter().all(|t| t.squeeze_from.is_none()));
    }

    #[test]
    fn the_toggle_stays_on_whole_pixels_of_an_odd_height() {
        let (_, y) = crafting().toggle_at(false, 241.0);
        assert_eq!(y, 120.0 - 49.0);
        let (x, y) = Mode::inventory().toggle_at(true, 241.0);
        assert_eq!((x, y), (104.0, 98.0));
    }

    #[test]
    fn an_open_book_covers_the_menu_only_when_narrow() {
        let mut panel = RecipeBookPanel::new(crafting(), false);
        assert!(!panel.covers_menu(300.0), "closed");
        panel.visible = true;
        assert!(panel.covers_menu(378.0));
        assert!(!panel.covers_menu(379.0));
    }

    /// A page of 20 buttons with `n` alternatives each.
    fn panel_with_alternatives(n: usize) -> RecipeBookPanel {
        let mut panel = RecipeBookPanel::new(crafting(), false);
        panel.visible = true;
        panel.size = (427.0, 240.0);
        panel.cells = (0..PER_PAGE)
            .map(|_| Cell {
                recipes: Vec::new(),
                craftable: true,
                alternatives: (0..n)
                    .map(|i| Alternative {
                        id: RecipeId(i.wrapping_as::<i32>()),
                        craftable: true,
                        grid: Vec::new(),
                    })
                    .collect(),
            })
            .collect();
        panel
    }

    #[test]
    fn the_popup_stays_near_the_middle_of_the_book() {
        let panel = panel_with_alternatives(3);
        let (xo, yo) = panel.origin();
        let popup = panel.popup_layout(4).expect("popup");
        assert_eq!(
            (popup.x, popup.y),
            (xo + 61.0, yo + 31.0),
            "moved two buttons left"
        );
        assert_eq!(popup.rect().2, 3.0 * BUTTON + 8.0);
        assert_eq!(popup.button(0), (popup.x + 4.0, popup.y + 5.0));

        let panel = panel_with_alternatives(17);
        let popup = panel.popup_layout(19).expect("popup");
        assert_eq!(popup.per_row, 5, "over 16: rows of five");
        assert_eq!((popup.x, popup.y), (xo + 11.0, yo + 31.0));
        assert_eq!(popup.rect().3, 4.0 * BUTTON + 8.0);
    }

    /// A mod's slot type, shown as its item.
    #[derive(Debug, PartialEq)]
    struct Glowing(&'static Item);

    impl SlotDisplayImpl for Glowing {
        fn collect(&self, out: &mut Vec<ItemStack>) {
            out.push(ItemStack::new(1, self.0));
        }
    }

    /// A mod's recipe type for its own machine.
    #[derive(Debug, PartialEq)]
    struct Press {
        input: SlotDisplay,
        result: SlotDisplay,
        station: SlotDisplay,
    }

    impl RecipeDisplayImpl for Press {
        fn result(&self) -> &SlotDisplay {
            &self.result
        }

        fn station(&self) -> &SlotDisplay {
            &self.station
        }

        fn placement(&self) -> Option<&'static str> {
            Some("testmod:press")
        }

        fn ghost_slots(&self, _: usize) -> Vec<(usize, &SlotDisplay)> {
            vec![(0, &self.input)]
        }

        fn mini_grid(&self) -> Vec<((usize, usize), &SlotDisplay)> {
            vec![((1, 1), &self.input)]
        }
    }

    /// Registers the press mod's types, book, category and tabs, as a mod
    /// would: the slot and recipe type ids, the book and the category.
    fn register_press_mod() -> (usize, usize, BookType, Category) {
        use melon_world::recipes::{
            CATEGORIES, CategoryInfo, RECIPE_TYPES, RecipeType, SLOT_TYPES, SlotType, TABS, TabInfo,
        };
        let slot = SLOT_TYPES
            .register(SlotType {
                name: "testmod:glowing",
                decode: |r| Ok(SlotDisplay::new(Glowing(r.reader().item_by_id()?))),
            })
            .expect("free");
        let recipe = RECIPE_TYPES
            .register(RecipeType {
                name: "testmod:press",
                decode: |r| {
                    Ok(RecipeDisplay::new(Press {
                        input: r.slot()?,
                        result: r.slot()?,
                        station: SlotDisplay::item(&Item::PISTON),
                    }))
                },
            })
            .expect("free");
        let book = BOOK_TYPES
            .register(BookTypeInfo {
                name: "testmod:press",
                wire: None,
                menu: None,
                placement: "testmod:press",
                grid: 1,
                grid_in_stock: false,
                result_slot: 1,
                first_input: 0,
                filter_name: "gui.recipebook.toggleRecipes.craftable",
                filter_sprites: "testmod_",
                overlay_sprites: "testmod",
                toggle_x: 20.0,
            })
            .expect("free");
        let book = BookType(u16::try_from(book).unwrap());
        let category = CATEGORIES
            .register(CategoryInfo {
                name: "testmod:press_plates",
                search: Some(book),
            })
            .expect("free");
        let category = Category(u16::try_from(category).unwrap());
        for (tab, icon) in [
            (Tab::Search(book), &Item::COMPASS),
            (Tab::Category(category), &Item::PISTON),
        ] {
            TABS.register(TabInfo {
                book,
                tab,
                icons: vec![icon],
            })
            .expect("free");
        }
        (slot, recipe, book, category)
    }

    /// `ClientboundRecipeBookAddPacket`: recipe 9 of the press, glowing iron
    /// ingots into iron bars.
    fn press_packet(slot: usize, recipe: usize, category: Category) -> Vec<u8> {
        let mut body = Vec::new();
        let mut var = |v: i32| melon_protocol::varint::write_var_int(&mut body, v).unwrap();
        var(1);
        var(9);
        var(recipe.wrapping_as::<i32>());
        var(slot.wrapping_as::<i32>());
        var(i32::from(Item::IRON_INGOT.id));
        var(4);
        var(i32::from(Item::IRON_BARS.id));
        var(0);
        var(i32::from(category.0));
        var(1);
        var(1);
        var(2);
        var(i32::from(Item::IRON_INGOT.id));
        body.extend([0, 0]);
        body
    }

    #[test]
    fn a_mods_recipe_type_decodes_and_shows_in_its_own_book_and_tabs() {
        use melon_net::play::game::recipes::{RecipeEvent, decode};
        use melon_protocol::packet::Reader;

        let (slot, recipe, book, category) = register_press_mod();
        let body = press_packet(slot, recipe, category);
        let event = decode(
            pumpkin_data::packet::clientbound::play::RECIPE_BOOK_ADD.0,
            &mut Reader::new(&body),
        );
        let Ok(Some(RecipeEvent::BookAdd { entries, .. })) = event else {
            panic!("not decoded");
        };
        let (entry, _) = entries.into_iter().next().expect("one entry");
        assert_eq!(entry.category, category);
        assert!(entry.display.downcast::<Press>().is_some());
        assert!(entry.display.station().shows(&Item::PISTON));

        let mut recipes = RecipeBook::default();
        recipes.add(entry);
        recipes.rebuild();
        recipes.set_book(book, true, false);
        recipes.set_book(BookType::CRAFTING, true, false);
        let mode = Mode::new(book).expect("registered");
        assert!(
            mode.settings(true, false).is_none(),
            "the server can't know it"
        );
        let mut panel = RecipeBookPanel::new(mode, false);
        let ingots = Stock::from_stacks(&[ItemStack::new(1, &Item::IRON_INGOT)]);
        let lang = Lang::empty();
        panel.tick(&mut recipes, ingots, (427.0, 240.0), &lang);
        assert!(panel.visible());
        let tabs: Vec<Tab> = panel.tabs.iter().map(|t| t.tab).collect();
        assert_eq!(tabs, [Tab::Search(book), Tab::Category(category)]);
        assert!(panel.tabs.iter().all(|t| t.visible));
        assert_eq!(panel.tabs[1].icons[0].item.id, Item::PISTON.id);
        assert_eq!(panel.cells.len(), 1);
        let cell = &panel.cells[0];
        assert!(cell.craftable);
        assert_eq!(cell.recipes[0].1[0].item.id, Item::IRON_BARS.id);
        assert_eq!(cell.alternatives[0].grid[0].0, (1, 1));
        assert_eq!(
            cell.alternatives[0].grid[0].1[0].item.id,
            Item::IRON_INGOT.id
        );

        // The ghost recipe fills the mod's menu slots.
        let display = &recipes.get(RecipeId(9)).expect("known").display;
        let ghost: Vec<(usize, u16)> = display
            .ghost_slots(mode.grid)
            .into_iter()
            .map(|(i, s)| (mode.input_slot(i), s.stacks()[0].item.id))
            .collect();
        assert_eq!(ghost, [(0, Item::IRON_INGOT.id)]);
        assert_eq!(mode.result_slot(), 1);

        // The crafting book doesn't list it.
        let mut crafting_panel = RecipeBookPanel::new(crafting(), false);
        crafting_panel.tick(&mut recipes, Stock::default(), (427.0, 240.0), &lang);
        assert!(crafting_panel.cells.is_empty());
    }
}
