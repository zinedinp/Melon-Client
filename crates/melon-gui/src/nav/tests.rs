use super::group::{AUTO_ORDER, neighbours};
use super::{Direction, Focus, GroupHint, GroupKey, NavMap, Node, Role};
use crate::widgets::Rect;

/// A 16 pixel slot at (`x`, `y`) of an 18 pixel grid.
fn slot(id: u32, x: f32, y: f32, group: GroupHint) -> Node<u32> {
    Node::new(id, Rect::new(x, y, 16.0, 16.0), group)
}

/// `cols` by `rows` slots from `first`, at (`x`, `y`).
fn grid(first: u32, x: f32, y: f32, (cols, rows): (u16, u16), group: &GroupHint) -> Vec<Node<u32>> {
    (0..rows)
        .flat_map(|row| (0..cols).map(move |col| (col, row)))
        .map(|(col, row)| {
            let id = first + u32::from(row * cols + col);
            let (dx, dy) = (f32::from(col) * 18.0, f32::from(row) * 18.0);
            slot(id, x + dx, y + dy, group.clone())
        })
        .collect()
}

/// A 9x3 chest over the player's inventory, as vanilla places them.
fn chest() -> NavMap<u32> {
    let mut nodes = grid(0, 8.0, 18.0, (9, 3), &GroupHint::role(Role::Container));
    nodes.extend(grid(
        27,
        8.0,
        84.0,
        (9, 3),
        &GroupHint::role(Role::Inventory),
    ));
    nodes.extend(grid(54, 8.0, 142.0, (9, 1), &GroupHint::role(Role::Hotbar)));
    NavMap::build(nodes)
}

#[test]
fn roles_sort_like_vanilla_tab_groups() {
    let nodes = vec![
        slot(0, 124.0, 35.0, GroupHint::role(Role::Result)),
        slot(1, 30.0, 17.0, GroupHint::role(Role::Input)),
        slot(2, 8.0, 142.0, GroupHint::role(Role::Hotbar)),
        slot(3, 8.0, 84.0, GroupHint::role(Role::Inventory)),
    ];
    let map = NavMap::build(nodes);
    let roles: Vec<i32> = map.groups().iter().map(|group| group.order).collect();
    assert_eq!(roles, [4, 8, 10, 11]);
}

#[test]
fn unhinted_slots_group_by_being_next_to_each_other() {
    // A mod's 3x3 grid, a lone slot apart from it, and a 2 row strip under it.
    let mut nodes = grid(0, 10.0, 10.0, (3, 3), &GroupHint::Auto);
    nodes.push(slot(9, 100.0, 28.0, GroupHint::Auto));
    nodes.extend(grid(10, 10.0, 80.0, (9, 2), &GroupHint::Auto));
    let map = NavMap::build(nodes);
    let sizes: Vec<usize> = map.groups().iter().map(|group| group.nodes.len()).collect();
    // Reading order: the grid (top 10), the lone slot (top 28), the strip.
    assert_eq!(sizes, [9, 1, 18]);
    assert!(map.groups().iter().all(|group| group.order == AUTO_ORDER));
    assert_eq!(map.groups()[0].key, GroupKey::Auto(0));
}

#[test]
fn the_hotbar_gap_splits_groups_and_sizes_must_match() {
    let a = Rect::new(8.0, 120.0, 16.0, 16.0);
    // 18 pitch: 2 apart.
    assert!(neighbours(a, Rect::new(26.0, 120.0, 16.0, 16.0)));
    assert!(neighbours(a, Rect::new(8.0, 138.0, 16.0, 16.0)));
    // The hotbar, 6 under the inventory's last row.
    assert!(!neighbours(a, Rect::new(8.0, 142.0, 16.0, 16.0)));
    // Diagonal, or another size.
    assert!(!neighbours(a, Rect::new(26.0, 138.0, 16.0, 16.0)));
    assert!(!neighbours(a, Rect::new(26.0, 120.0, 20.0, 20.0)));
    // Buttons touching (the stonecutter's 16x18 recipes).
    assert!(neighbours(
        Rect::new(52.0, 14.0, 16.0, 18.0),
        Rect::new(68.0, 14.0, 16.0, 18.0)
    ));
}

#[test]
fn named_groups_join_across_the_screen_and_take_their_order() {
    let nodes = vec![
        slot(
            0,
            0.0,
            0.0,
            GroupHint::Named {
                name: "mod:tank".into(),
                order: 3,
            },
        ),
        slot(
            1,
            200.0,
            200.0,
            GroupHint::Named {
                name: "mod:tank".into(),
                order: 3,
            },
        ),
        slot(2, 50.0, 50.0, GroupHint::role(Role::Input)),
    ];
    let map = NavMap::build(nodes);
    assert_eq!(map.groups().len(), 2);
    assert_eq!(map.groups()[0].key, GroupKey::Named("mod:tank".into()));
    assert_eq!(map.groups()[0].nodes, [0, 1]);
}

#[test]
fn arrows_move_in_the_grid_and_cross_to_the_next_group() {
    let map = chest();
    let mut focus = Focus::default();
    // Without focus an arrow takes the first group's first slot.
    assert_eq!(focus.arrow(&map, Direction::Down), Some(0));
    assert_eq!(focus.arrow(&map, Direction::Right), Some(1));
    assert_eq!(focus.arrow(&map, Direction::Down), Some(10));
    // Nothing left of the first column, nothing above the top row.
    focus.set(&map, 9);
    assert_eq!(focus.arrow(&map, Direction::Left), None);
    assert_eq!(focus.current(), Some(9));
    // Down from the chest's last row: the inventory slot under it.
    focus.set(&map, 22);
    assert_eq!(focus.arrow(&map, Direction::Down), Some(31));
    // And from the inventory's last row down over the gap to the hotbar.
    focus.set(&map, 49);
    assert_eq!(focus.arrow(&map, Direction::Down), Some(58));
    assert_eq!(focus.arrow(&map, Direction::Down), None);
    assert_eq!(focus.arrow(&map, Direction::Up), Some(49));
}

#[test]
fn arrows_fall_back_to_the_nearest_slot_that_way() {
    // The crafting table: the result right of the 3x3 grid's middle row.
    let mut nodes = grid(1, 30.0, 17.0, (3, 3), &GroupHint::role(Role::Input));
    nodes.push(slot(0, 124.0, 35.0, GroupHint::role(Role::Result)));
    let map = NavMap::build(nodes);
    let mut focus = Focus::default();
    // The middle row's last slot overlaps the result: straight there.
    focus.set(&map, 6);
    assert_eq!(focus.arrow(&map, Direction::Right), Some(0));
    assert_eq!(focus.arrow(&map, Direction::Left), Some(6));
    // The top row's last slot is not level with it but still reaches it.
    focus.set(&map, 3);
    assert_eq!(focus.arrow(&map, Direction::Right), Some(0));
}

#[test]
fn ties_go_to_the_node_most_level_with_the_focus() {
    // A tall button left of a column of three slots, all as near: the middle one.
    let mut nodes = grid(1, 40.0, 0.0, (1, 3), &GroupHint::role(Role::Input));
    nodes.push(Node::new(
        0,
        Rect::new(0.0, 0.0, 20.0, 52.0),
        GroupHint::role(Role::BeforeInput),
    ));
    let map = NavMap::build(nodes);
    let mut focus = Focus::default();
    focus.set(&map, 0);
    assert_eq!(focus.arrow(&map, Direction::Right), Some(2));
}

#[test]
fn tab_goes_round_the_groups_and_remembers_each_groups_slot() {
    let map = chest();
    let mut focus = Focus::default();
    assert_eq!(focus.tab(&map, false), Some(0));
    focus.set(&map, 13);
    assert_eq!(focus.tab(&map, false), Some(27));
    assert_eq!(focus.tab(&map, false), Some(54));
    // Round to the chest, back on the slot it had.
    assert_eq!(focus.tab(&map, false), Some(13));
    assert_eq!(focus.tab(&map, true), Some(54));
    // Without focus, backwards starts at the last group.
    focus.clear();
    assert_eq!(focus.tab(&map, true), Some(54));
}

#[test]
fn disabled_nodes_are_skipped_and_rebuilds_keep_the_focus() {
    let mut nodes = grid(0, 8.0, 18.0, (3, 1), &GroupHint::role(Role::Equipment));
    nodes[1].enabled = false;
    nodes.push(slot(9, 8.0, 84.0, GroupHint::role(Role::Inventory)));
    let map = NavMap::build(nodes.clone());
    let mut focus = Focus::default();
    focus.set(&map, 0);
    assert_eq!(focus.arrow(&map, Direction::Right), Some(2));

    // Rebuilt the same: the focus stays.
    let same = NavMap::build(nodes.clone());
    focus.sync(&same);
    assert_eq!(focus.current(), Some(2));
    // Its node turned off: the focus goes, and Tab no longer comes back to it.
    nodes[2].enabled = false;
    let changed = NavMap::build(nodes);
    focus.sync(&changed);
    assert_eq!(focus.current(), None);
    assert_eq!(focus.tab(&changed, false), Some(0));
}

#[test]
fn an_empty_map_has_nothing_to_focus() {
    let map: NavMap<u32> = NavMap::build(Vec::new());
    let mut focus = Focus::default();
    assert!(map.is_empty());
    assert_eq!(focus.tab(&map, false), None);
    assert_eq!(focus.arrow(&map, Direction::Up), None);
}
