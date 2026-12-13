//! 26.4's gameplay screen keyboard navigation, done the Melon way: the keys move a
//! focus over whatever is open (a menu's slots and buttons, the modules' panels) and
//! the pointer goes along, so hovering, tooltips, clicks, drags and the hotbar and
//! drop keys work on the focus exactly as they do under the mouse.
//!
//! - Tab and Shift+Tab: the next or previous group (`Slot.Section`), back on the
//!   node last focused there;
//! - the arrows: the nearest node that way, in the group first;
//! - Enter or Space: the left button, with Control the right one; Shift as for the
//!   mouse (quick move). Let go, it is released: a second press within the double
//!   click time collects (`PICKUP_ALL`), and arrows while it is held drag the carried
//!   stack across the slots (quick craft);
//! - the mouse leads again once it moves [`MOUSE_ANCHOR`] from where the keys took
//!   over, or clicks.
//!
//! A controller's d-pad, stick and buttons stand for the same keys.

use std::hash::Hash;

use melon_settings::input::InputBind;

use super::{Direction, Focus, NavMap, Node};
use crate::overlay::container_input::MouseButtonKind;
use crate::widgets::Rect;

/// How far the mouse must move from where the keys took over to lead again
/// (`InputType` switching's anchor, in GUI pixels).
pub const MOUSE_ANCHOR: f32 = 7.0;

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NavKey {
    /// The focus moved; the pointer goes to `at` on screen.
    Moved { at: (f32, f32) },
    /// Enter or Space went down: this button, at the focus.
    Press(MouseButtonKind),
    /// Taken, nothing to do (a held key repeating, nothing that way).
    Taken,
}

/// The keys' focus over what is open.
#[derive(Debug)]
pub struct KeyNav<Id> {
    map: NavMap<Id>,
    focus: Focus<Id>,
    /// The real mouse when the keys took over; `None` while the mouse leads.
    anchor: Option<(f32, f32)>,
    /// The real mouse.
    mouse: (f32, f32),
    /// Enter or Space down, as the bind and the button it stands for.
    held: Option<(InputBind, MouseButtonKind)>,
}

impl<Id> Default for KeyNav<Id> {
    fn default() -> Self {
        Self {
            map: NavMap::default(),
            focus: Focus::default(),
            anchor: None,
            mouse: (0.0, 0.0),
            held: None,
        }
    }
}

impl<Id: Copy + Eq + Hash> KeyNav<Id> {
    /// What can be focused now, on screen.
    pub fn rebuild(&mut self, nodes: Vec<Node<Id>>) {
        self.map = NavMap::build(nodes);
        self.focus.sync(&self.map);
    }

    /// Something else opened: nothing focused, the mouse leads.
    pub fn reset(&mut self) {
        *self = Self {
            mouse: self.mouse,
            ..Self::default()
        };
    }

    /// Whether the keys lead (the pointer is at the focus).
    #[must_use]
    pub fn leads(&self) -> bool {
        self.anchor.is_some()
    }

    #[must_use]
    pub fn focused(&self) -> Option<Id> {
        self.focus.current()
    }

    /// The focused node's rectangle while the keys lead.
    #[must_use]
    pub fn focused_rect(&self) -> Option<Rect> {
        self.anchor?;
        Some(self.map.node(self.focus.current()?)?.rect)
    }

    /// The middle of the focused node while the keys lead.
    #[must_use]
    pub fn cursor(&self) -> Option<(f32, f32)> {
        self.anchor?;
        let rect = self.map.node(self.focus.current()?)?.rect;
        Some(center(rect))
    }

    /// The real mouse moved to `at`: whether it leads (the pointer follows it).
    pub fn mouse_moved(&mut self, at: (f32, f32)) -> bool {
        self.mouse = at;
        match self.anchor {
            // A held Enter keeps the keys' drag going.
            Some(anchor)
                if self.held.is_some()
                    || (at.0 - anchor.0).hypot(at.1 - anchor.1) < MOUSE_ANCHOR =>
            {
                false
            }
            Some(_) => {
                self.anchor = None;
                true
            }
            None => true,
        }
    }

    /// A real mouse button: the mouse leads again from where it is, which `Some` gives
    /// when the pointer must go back there first.
    pub fn mouse_button(&mut self) -> Option<(f32, f32)> {
        self.anchor.take().map(|_| self.mouse)
    }

    /// The node at `at` gets the focus, for the keys to go on from what was clicked.
    pub fn clicked_at(&mut self, at: (f32, f32)) {
        let hit = self
            .map
            .nodes()
            .iter()
            .rev()
            .find(|node| node.enabled && node.rect.contains(at.0, at.1))
            .map(|node| node.id);
        if let Some(id) = hit {
            self.focus.set(&self.map, id);
        }
    }

    /// A key went down (repeats too); `None` when it isn't one of the navigation's.
    pub fn key(&mut self, bind: &InputBind, shift: bool, control: bool) -> Option<NavKey> {
        if is_press(bind) {
            return Some(self.press(bind, control));
        }
        let tab = bind.name() == "key.keyboard.tab";
        let dir = direction(bind);
        if (!tab && dir.is_none()) || self.map.is_empty() {
            return None;
        }
        let moved = match dir {
            Some(dir) => self.arrow(dir),
            None => self.focus.tab(&self.map, shift),
        };
        let Some(target) = moved else {
            return Some(NavKey::Taken);
        };
        if self.anchor.is_none() {
            self.anchor = Some(self.mouse);
        }
        let rect = self.map.node(target).map_or_else(Rect::default, |n| n.rect);
        Some(NavKey::Moved { at: center(rect) })
    }

    /// An arrow; the first after the mouse led, with nothing focused, starts at the
    /// first group rather than nowhere.
    fn arrow(&mut self, dir: Direction) -> Option<Id> {
        if self.focus.current().is_none() {
            return self.focus.tab(&self.map, false);
        }
        self.focus.arrow(&self.map, dir)
    }

    fn press(&mut self, bind: &InputBind, control: bool) -> NavKey {
        if self.held.is_some() || !self.leads() || self.focus.current().is_none() {
            return NavKey::Taken;
        }
        let button = if control {
            MouseButtonKind::Right
        } else {
            MouseButtonKind::Left
        };
        self.held = Some((bind.clone(), button));
        NavKey::Press(button)
    }

    /// A key went up: the button Enter or Space stood for, if it was that one.
    pub fn released(&mut self, bind: &InputBind) -> Option<MouseButtonKind> {
        if self.held.as_ref().is_some_and(|(held, _)| held == bind) {
            self.held.take().map(|(_, button)| button)
        } else {
            None
        }
    }
}

/// Enter or Space: a click at the focus.
#[must_use]
pub fn is_press(bind: &InputBind) -> bool {
    matches!(
        bind.name(),
        "key.keyboard.enter" | "key.keyboard.keypad.enter" | "key.keyboard.space"
    )
}

/// The arrow a bind is, if it is one.
#[must_use]
pub fn direction(bind: &InputBind) -> Option<Direction> {
    Direction::ALL
        .into_iter()
        .find(|dir| dir.key_name() == bind.name())
}

fn center(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::{GroupHint, Role};
    use miraculix::cast::Cast;

    fn key(name: &str) -> InputBind {
        InputBind::new(format!("key.keyboard.{name}"))
    }

    /// A chest's 27 slots over the 36 of the inventory, panel at (0, 0).
    fn chest() -> KeyNav<usize> {
        let grid = |first: usize, y: f32, rows: usize, role| {
            (0..rows * 9).map(move |i| {
                let (column, row) = ((i % 9).nearest_as::<f32>(), (i / 9).nearest_as::<f32>());
                let rect = Rect::new(8.0 + column * 18.0, y + row * 18.0, 16.0, 16.0);
                Node::new(first + i, rect, GroupHint::role(role))
            })
        };
        let nodes = grid(0, 18.0, 3, Role::Container)
            .chain(grid(27, 84.0, 3, Role::Inventory))
            .chain(grid(54, 142.0, 1, Role::Hotbar))
            .collect();
        let mut nav = KeyNav::default();
        nav.rebuild(nodes);
        nav
    }

    fn moved(nav: &mut KeyNav<usize>, name: &str, shift: bool) -> (f32, f32) {
        match nav.key(&key(name), shift, false) {
            Some(NavKey::Moved { at }) => at,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tab_goes_from_the_chest_to_the_inventory_to_the_hotbar() {
        let mut nav = chest();
        assert_eq!(moved(&mut nav, "tab", false), (16.0, 26.0));
        assert_eq!(nav.focused(), Some(0));
        assert_eq!(moved(&mut nav, "tab", false), (16.0, 92.0));
        assert_eq!(nav.focused(), Some(27));
        assert_eq!(moved(&mut nav, "tab", false), (16.0, 150.0));
        assert_eq!(moved(&mut nav, "tab", true), (16.0, 92.0));
        assert!(nav.leads());
    }

    #[test]
    fn enter_presses_and_releases_the_button_it_stands_for() {
        let mut nav = chest();
        let enter = key("enter");
        // Nothing focused, the mouse leads: Enter is the keys' but does nothing.
        assert_eq!(nav.key(&enter, false, false), Some(NavKey::Taken));
        assert_eq!(nav.released(&enter), None);
        moved(&mut nav, "down", false);
        assert_eq!(
            nav.key(&enter, false, true),
            Some(NavKey::Press(MouseButtonKind::Right))
        );
        // Repeats while held are taken without a second press.
        assert_eq!(nav.key(&enter, false, true), Some(NavKey::Taken));
        moved(&mut nav, "right", false);
        assert_eq!(nav.released(&key("space")), None);
        assert_eq!(nav.released(&enter), Some(MouseButtonKind::Right));
    }

    #[test]
    fn the_mouse_leads_again_once_it_moves_7_pixels_or_clicks() {
        let mut nav = chest();
        assert!(nav.mouse_moved((100.0, 100.0)));
        moved(&mut nav, "tab", false);
        assert_eq!(nav.cursor(), Some((16.0, 26.0)));
        assert!(!nav.mouse_moved((104.0, 104.0)));
        assert!(nav.leads());
        assert!(nav.mouse_moved((105.0, 105.0)));
        assert!(!nav.leads());
        assert_eq!(nav.cursor(), None);
        moved(&mut nav, "tab", false);
        assert_eq!(nav.mouse_button(), Some((105.0, 105.0)));
        assert_eq!(nav.mouse_button(), None);
    }

    #[test]
    fn a_click_moves_the_focus_and_a_reset_forgets_it() {
        let mut nav = chest();
        nav.clicked_at((30.0, 150.0));
        assert_eq!(nav.focused(), Some(55));
        moved(&mut nav, "right", false);
        assert_eq!(nav.focused(), Some(56));
        nav.reset();
        assert_eq!(nav.focused(), None);
        assert!(!nav.leads());
    }

    #[test]
    fn other_keys_are_not_the_navigations() {
        let mut nav = chest();
        assert_eq!(nav.key(&key("e"), false, false), None);
        let mut empty = KeyNav::<usize>::default();
        assert_eq!(empty.key(&key("tab"), false, false), None);
    }
}
