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
fn the_repeat_key_places_the_last_recipe_again() {
    let lang = Lang::empty();
    let mut book = open_book();
    let mut panel = RecipeBookPanel::new(crafting(), false);
    let planks = Stock::from_stacks(&[ItemStack::new(4, &Item::OAK_PLANKS)]);
    panel.tick(&mut book, planks, (427.0, 240.0), &lang);
    let binds = KeyBinds::default();
    let repeat = InputBind::new("key.keyboard.r");
    let press = |panel: &mut RecipeBookPanel, max| panel.key(&book, Some(&repeat), &binds, 7, max);
    assert!(press(&mut panel, false).is_none(), "nothing placed yet");
    panel.place_clicked(&book, RecipeId(0), 7, false);
    let actions = press(&mut panel, true).expect("the book took the key");
    assert!(matches!(
        actions.as_slice(),
        [
            OverlayAction::Sound(_),
            OverlayAction::Recipe(RecipeAction::Place {
                container: 7,
                recipe: 0,
                max: true,
            })
        ]
    ));
    panel.visible = false;
    assert!(press(&mut panel, false).is_none(), "the book is closed");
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
