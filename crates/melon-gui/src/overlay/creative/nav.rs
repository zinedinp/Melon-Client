//! The keys over the creative screen (26.4 leaves it out; Melon's navigation takes
//! it in): the picker or the inventory tab's slots, the hotbar, and the tabs above
//! and below the panel.

use super::{COLUMNS, CreativeOverlay, ROWS, SEARCH_BOX, Slot, TAB_HEIGHT, TAB_WIDTH};
use crate::nav::{Direction, GroupHint, Node, Role};
use crate::overlay::OverlayNode;
use crate::overlay::menu_layout::SLOT_SIZE;
use crate::widgets::Rect;
use melon_world::creative_tabs::{Row, TabType, tabs};
use melon_world::inventory;

/// Where Tab finds the tab rows: the top one before everything, the bottom one after.
const TOP_TABS: i32 = -1;
const BOTTOM_TABS: i32 = 12;

impl CreativeOverlay {
    /// The search tab's field on screen, a pixel around its text.
    pub(super) fn search_rect(&self) -> Option<Rect> {
        let (x, y, w, h) = SEARCH_BOX;
        (self.tab_type() == TabType::Search)
            .then(|| Rect::new(self.left + x - 1.0, self.top + y - 1.0, w + 2.0, h + 2.0))
    }

    pub(super) fn nav_nodes(&self) -> Vec<Node<OverlayNode>> {
        let slots = self.slots().map(|(index, slot, (x, y))| {
            let role = match slot {
                Slot::Picker(_) => GroupHint::role(Role::Container),
                Slot::Destroy => GroupHint::Role {
                    role: Role::Hotbar,
                    part: 1,
                },
                Slot::Player(slot) if inventory::HOTBAR_SLOTS.contains(&slot) => {
                    GroupHint::role(Role::Hotbar)
                }
                Slot::Player(slot) if slot < 9 || slot == inventory::OFFHAND_SLOT => {
                    GroupHint::role(Role::Equipment)
                }
                Slot::Player(_) => GroupHint::role(Role::Inventory),
            };
            let rect = Rect::new(self.left + x, self.top + y, SLOT_SIZE, SLOT_SIZE);
            Node::new(OverlayNode::Slot(index), rect, role)
        });
        let tabs = self.tabs.iter().enumerate().map(|(index, &tab)| {
            let tab = &tabs()[tab];
            let (x, y) = Self::tab_position(tab);
            let (name, order) = match tab.row {
                Row::Top => ("creative.tabs.top", TOP_TABS),
                Row::Bottom => ("creative.tabs.bottom", BOTTOM_TABS),
            };
            let rect = Rect::new(self.left + x, self.top + y, TAB_WIDTH, TAB_HEIGHT);
            let group = GroupHint::Named {
                name: name.to_owned(),
                order,
            };
            Node::new(OverlayNode::Widget(index), rect, group)
        });
        // The search field after the tabs: a controller types there by its keyboard.
        let search = self.search_rect().map(|rect| {
            let group = GroupHint::Named {
                name: "creative.search".to_owned(),
                order: 0,
            };
            Node::new(OverlayNode::Widget(self.tabs.len()), rect, group)
        });
        slots.chain(tabs).chain(search).collect()
    }

    /// An arrow off the picker's top or bottom row scrolls it a row.
    pub(super) fn nav_scroll_picker(&mut self, node: OverlayNode, dir: Direction) -> bool {
        let OverlayNode::Slot(index) = node else {
            return false;
        };
        if index >= ROWS * COLUMNS || !matches!(self.slot_kind(index), Some(Slot::Picker(_))) {
            return false;
        }
        let row = index / COLUMNS;
        let lines = match dir {
            Direction::Up if row == 0 && self.first_row() > 0 => 1.0,
            Direction::Down if row + 1 == ROWS && self.first_row() < self.extra_rows() => -1.0,
            _ => return false,
        };
        self.scroll_picker(lines);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::creative::CreativeOverlay;

    #[test]
    fn the_picker_its_hotbar_and_the_tab_rows_are_stops() {
        let none = std::env::temp_dir().join("melon-creative-nav-no-hotbars");
        let hotbars = melon_world::hotbars::Hotbars::load(&none);
        let overlay = CreativeOverlay::new((427.0, 240.0), &hotbars, 0, false);
        let nodes = overlay.nav_nodes();
        let count = |group: &GroupHint| nodes.iter().filter(|n| &n.group == group).count();
        assert_eq!(count(&GroupHint::role(Role::Container)), ROWS * COLUMNS);
        assert_eq!(count(&GroupHint::role(Role::Hotbar)), 9);
        let tabs = nodes
            .iter()
            .filter(|n| matches!(n.id, OverlayNode::Widget(_)))
            .count();
        assert_eq!(tabs, overlay.tabs.len());
    }

    #[test]
    fn losing_the_permission_leaves_the_operator_tab() {
        let none = std::env::temp_dir().join("melon-creative-operator-no-hotbars");
        let hotbars = melon_world::hotbars::Hotbars::load(&none);
        let tab = tabs().iter().position(|t| t.operator_only).unwrap();
        let mut overlay = CreativeOverlay::new((427.0, 240.0), &hotbars, tab, true);
        assert_eq!(overlay.tab_index(), tab);
        assert!(!overlay.items.is_empty());
        overlay.set_operator(false, &hotbars);
        assert_eq!(overlay.tab_index(), 0);
        assert!(!overlay.tabs.contains(&tab));
    }
}
