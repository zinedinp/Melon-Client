use super::*;
use melon_world::inventory::merchant::Offers;
use melon_world::inventory::{ContainerKind, empty};
use pumpkin_data::item::Item;

/// The panel's top left corner in these tests.
const PANEL: (f32, f32) = (40.0, 30.0);

/// The mouse at `(x, y)` of the panel.
fn mouse(x: f32, y: f32) -> Frame {
    Frame {
        left: PANEL.0,
        top: PANEL.1,
        cursor: (PANEL.0 + x, PANEL.1 + y),
    }
}

fn offer(cost: u8, discount: i32) -> Offer {
    Offer {
        base_cost_a: ItemStack::new(cost, &Item::EMERALD).into(),
        cost_b: empty().into(),
        result: ItemStack::new(6, &Item::BREAD).into(),
        uses: 0,
        max_uses: 12,
        xp: 1,
        special_price_diff: -discount,
        price_multiplier: 0.05,
        demand: 0,
    }
}

fn menu(count: usize) -> OpenContainer {
    let mut menu = OpenContainer::new(1, ContainerKind::Merchant, "Farmer");
    menu.set_offers(Offers {
        offers: vec![offer(5, 0); count],
        ..Offers::default()
    });
    menu
}

fn repeat_key() -> InputBind {
    InputBind::new("key.keyboard.r")
}

/// The trade `action` picks, if it does.
fn picked(action: Option<OverlayAction>) -> Option<usize> {
    match action? {
        OverlayAction::SelectTrade(index) => Some(index),
        OverlayAction::Sequence(actions) => actions.into_iter().find_map(|a| picked(Some(a))),
        _ => None,
    }
}

fn left(screen: &mut MerchantScreen, at: Frame, count: usize) -> Option<OverlayAction> {
    screen.click(at, MouseButtonKind::Left, &repeat_key(), count)
}

#[test]
fn a_click_picks_the_trade_shown_there() {
    let mut screen = MerchantScreen::default();
    assert_eq!(picked(left(&mut screen, mouse(20.0, 60.0), 12)), Some(2));
    // A row and a half further down.
    screen.scroll.wheel(-30.0, height(12));
    assert_eq!(picked(left(&mut screen, mouse(20.0, 60.0), 12)), Some(3));
    assert_eq!(screen.selected, 3);
    // The rest of the second row is hidden above the list, and of the last below it.
    assert_eq!(picked(left(&mut screen, mouse(20.0, 17.0), 12)), None);
    assert_eq!(picked(left(&mut screen, mouse(20.0, 157.0), 12)), None);
    assert_eq!(picked(left(&mut screen, mouse(20.0, 18.0), 12)), Some(1));
    // Below the last of a few.
    let mut screen = MerchantScreen::default();
    assert_eq!(picked(left(&mut screen, mouse(20.0, 60.0), 2)), None);
}

#[test]
fn only_the_left_button_picks() {
    let mut screen = MerchantScreen::default();
    for button in [MouseButtonKind::Right, MouseButtonKind::Middle] {
        let action = screen.click(mouse(20.0, 30.0), button, &repeat_key(), 5);
        assert!(action.is_none(), "{button:?}");
    }
    assert!(!screen.picked);
}

#[test]
fn the_repeat_key_needs_a_picked_trade() {
    let mut screen = MerchantScreen::default();
    let middle = InputBind::new("key.mouse.middle");
    let anywhere = mouse(200.0, 100.0);
    let press =
        |screen: &mut MerchantScreen| screen.click(anywhere, MouseButtonKind::Middle, &middle, 9);
    assert_eq!(picked(screen.repeat()), None);
    assert_eq!(picked(press(&mut screen)), None);
    left(&mut screen, mouse(20.0, 80.0), 9);
    assert_eq!(picked(screen.repeat()), Some(3));
    assert_eq!(picked(press(&mut screen)), Some(3));
}

#[test]
fn the_bar_is_held_and_not_the_trades_beside_it() {
    let mut screen = MerchantScreen::default();
    let content = height(12);
    let taken = left(&mut screen, mouse(95.0, 20.0), 12);
    assert!(matches!(taken, Some(OverlayAction::None)));
    screen
        .scroll
        .drag(PANEL.1 + 76.0, PANEL.1 + AREA.y, content);
    assert_eq!(screen.scroll.offset(), 50.0);
    screen.release();
    // With nothing to scroll the bar is off.
    let mut screen = MerchantScreen::default();
    assert!(left(&mut screen, mouse(95.0, 20.0), 6).is_none());
}

#[test]
fn the_arrows_go_through_the_whole_list() {
    use crate::nav::KeyNav;
    let menu = menu(12);
    let mut screen = MerchantScreen::default();
    let mut nav = KeyNav::default();
    let nodes = |screen: &MerchantScreen| {
        let nodes = screen.nav_nodes(&menu).into_iter().enumerate();
        nodes
            .map(|(index, node)| node.map_id(|()| index))
            .collect::<Vec<_>>()
    };
    let mut press = |screen: &mut MerchantScreen, dir: Direction| {
        nav.rebuild(nodes(screen));
        if let Some(index) = nav.focused() {
            assert!(!screen.nav_scroll(index, dir, &menu));
            nav.rebuild(nodes(screen));
        }
        nav.key(&InputBind::new(dir.key_name()), false, false);
        let at = nav.focused_rect().expect("a trade has the focus");
        assert!(at.y >= AREA.y - 10.0 && at.bottom() <= AREA.bottom() + 10.0);
        nav.focused()
    };
    let down: Vec<_> = (0..13)
        .map(|_| press(&mut screen, Direction::Down))
        .collect();
    let expected: Vec<_> = (0..12).chain([11]).map(Some).collect();
    assert_eq!(down, expected);
    let up: Vec<_> = (0..12).map(|_| press(&mut screen, Direction::Up)).collect();
    let expected: Vec<_> = (0..11).rev().chain([0]).map(Some).collect();
    assert_eq!(up, expected);
}

#[test]
fn a_trade_is_told_in_words() {
    let lang = Lang::from_pairs(&[
        ("narration.count_and_item", "%s %s"),
        ("narration.trade_offer.one_cost", "%s for %s"),
        ("narration.trade_offer.two_costs", "%s and %s for %s"),
        ("narration.trade_offer.out_of_stock", "%s, sold out"),
        ("item.minecraft.emerald", "Emerald"),
        ("item.minecraft.bread", "Bread"),
        ("item.minecraft.book", "Book"),
    ]);
    let mut trade = offer(5, 2);
    assert_eq!(in_words(&lang, &trade), "3 Emerald for 6 Bread");
    trade.cost_b = ItemStack::new(1, &Item::BOOK).into();
    trade.uses = 12;
    let words = "3 Emerald and 1 Book for 6 Bread, sold out";
    assert_eq!(in_words(&lang, &trade), words);
}
