//! 26.4's gameplay screen keyboard navigation for the slot menus, done the Melon way:
//! the keys move a focus over the menu's [`Node`]s (its slots and whatever its screen
//! adds) and the overlay's cursor goes along, so hovering, tooltips, clicks, drags and
//! the hotbar and drop keys work on the focus as they do under the mouse.
//!
//! - Tab and Shift+Tab: the next or previous group (`Slot.Section`), back on the slot
//!   last focused there;
//! - the arrows: the nearest node that way, in the group first;
//! - Enter or Space: the left button, with Control the right one; Shift as for the
//!   mouse (quick move). Let go, it is released: a second press within the double
//!   click time collects (`PICKUP_ALL`), and arrows while it is held drag the carried
//!   stack across the slots (quick craft);
//! - the mouse takes over again once it moves [`MOUSE_ANCHOR`] away from where it was.
//!
//! The nodes are relative to the panel, so the focus outlives a moved panel.

use melon_settings::input::InputBind;

use super::container_input::MouseButtonKind;
use crate::nav::{Direction, Focus, GroupHint, NavMap, Node};
use crate::widgets::Rect;

/// How far the mouse must move from where the keys took over to lead again
/// (`InputType` switching's anchor, in GUI pixels).
pub(crate) const MOUSE_ANCHOR: f32 = 7.0;

/// What can have the focus in a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    /// A menu slot.
    Slot(usize),
    /// The `n`th of what the menu's screen lists ([`super::menus::MenuScreen::nav_nodes`]).
    Widget(usize),
}

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum NavKey {
    /// The focus moved; the cursor goes to this point of the panel. `dragging`:
    /// Enter or Space is held.
    Moved { at: (f32, f32), dragging: bool },
    /// Enter or Space went down: this button, at the focus.
    Press(MouseButtonKind),
    /// Taken, nothing to do (a held key repeating, nothing that way).
    Taken,
}

/// The focus of a menu's keys.
#[derive(Debug, Default)]
pub(crate) struct KeyNav {
    map: NavMap<Target>,
    focus: Focus<Target>,
    /// The real mouse when the keys took over; `None` while the mouse leads.
    anchor: Option<(f32, f32)>,
    /// The real mouse.
    mouse: (f32, f32),
    /// Enter or Space down, as the bind and the button it stands for.
    held: Option<(InputBind, MouseButtonKind)>,
}

impl KeyNav {
    /// The menu's nodes now: its slots and its screen's widgets.
    pub(crate) fn rebuild(&mut self, nodes: Vec<Node<Target>>) {
        self.map = NavMap::build(nodes);
        self.focus.sync(&self.map);
    }

    /// Whether the keys lead (the cursor is at the focus).
    pub(crate) fn leads(&self) -> bool {
        self.anchor.is_some()
    }

    pub(crate) fn focused(&self) -> Option<Target> {
        self.focus.current()
    }

    /// The middle of the focused node, relative to the panel, while the keys lead.
    pub(crate) fn cursor(&self) -> Option<(f32, f32)> {
        self.anchor?;
        let rect = self.map.node(self.focus.current()?)?.rect;
        Some(center(rect))
    }

    /// The real mouse moved to `at`: whether it leads (the cursor follows it).
    pub(crate) fn mouse_moved(&mut self, at: (f32, f32)) -> bool {
        self.mouse = at;
        match self.anchor {
            Some(anchor)
                if (at.0 - anchor.0).hypot(at.1 - anchor.1) < MOUSE_ANCHOR
                    && self.held.is_none() =>
            {
                false
            }
            Some(_) if self.held.is_some() => false,
            Some(_) => {
                self.anchor = None;
                true
            }
            None => true,
        }
    }

    /// A real mouse button: the mouse leads again, at where it is.
    pub(crate) fn mouse_button(&mut self) -> Option<(f32, f32)> {
        self.anchor.take().map(|_| self.mouse)
    }

    /// A key went down (repeats too).
    pub(crate) fn key(&mut self, bind: &InputBind, shift: bool, control: bool) -> Option<NavKey> {
        let moved = match bind.name() {
            "key.keyboard.tab" => self.focus.tab(&self.map, shift),
            "key.keyboard.up" => self.arrow(Direction::Up),
            "key.keyboard.down" => self.arrow(Direction::Down),
            "key.keyboard.left" => self.arrow(Direction::Left),
            "key.keyboard.right" => self.arrow(Direction::Right),
            "key.keyboard.enter" | "key.keyboard.keypad.enter" | "key.keyboard.space" => {
                return Some(self.press(bind, control));
            }
            _ => return None,
        };
        if self.map.is_empty() {
            return None;
        }
        let Some(target) = moved else {
            return Some(NavKey::Taken);
        };
        if self.anchor.is_none() {
            self.anchor = Some(self.mouse);
        }
        let rect = self.map.node(target).map_or_else(Rect::default, |n| n.rect);
        Some(NavKey::Moved {
            at: center(rect),
            dragging: self.held.is_some(),
        })
    }

    /// An arrow; the first press after the mouse led starts where the mouse is
    /// rather than jumping from an old focus.
    fn arrow(&mut self, dir: Direction) -> Option<Target> {
        if self.anchor.is_none() && self.focus.current().is_none() {
            return self.focus.tab(&self.map, false);
        }
        self.focus.arrow(&self.map, dir)
    }

    fn press(&mut self, bind: &InputBind, control: bool) -> NavKey {
        if self.held.is_some() {
            return NavKey::Taken;
        }
        if !self.leads() || self.focus.current().is_none() {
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
    pub(crate) fn released(&mut self, bind: &InputBind) -> Option<MouseButtonKind> {
        if self.held.as_ref().is_some_and(|(held, _)| held == bind) {
            self.held.take().map(|(_, button)| button)
        } else {
            None
        }
    }

    /// Focuses `target` where a click went, for the keys to go on from there.
    pub(crate) fn clicked(&mut self, target: Target) {
        self.focus.set(&self.map, target);
    }
}

/// The nodes of a menu: `slots` slots of `layout` and its screen's `widgets`.
pub(crate) fn nodes(
    layout: &super::menu_layout::MenuLayout,
    slots: usize,
    widgets: Vec<(Rect, GroupHint)>,
) -> Vec<Node<Target>> {
    layout
        .nav_nodes(slots)
        .map(|node| Node {
            id: Target::Slot(node.id),
            rect: node.rect,
            group: node.group,
            enabled: node.enabled,
        })
        .chain(
            widgets
                .into_iter()
                .enumerate()
                .map(|(index, (rect, group))| Node::new(Target::Widget(index), rect, group)),
        )
        .collect()
}

fn center(rect: Rect) -> (f32, f32) {
    (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Role;
    use crate::overlay::menu_layout::MenuLayout;

    fn key(name: &str) -> InputBind {
        InputBind::new(format!("key.keyboard.{name}"))
    }

    fn chest() -> KeyNav {
        let layout = MenuLayout::new(176.0, 166.0)
            .role(Role::Container)
            .grid(8.0, 18.0, 9, 3)
            .player_inventory(8.0, 84.0);
        let mut nav = KeyNav::default();
        nav.rebuild(nodes(&layout, 63, Vec::new()));
        nav
    }

    #[test]
    fn tab_goes_from_the_chest_to_the_inventory_to_the_hotbar() {
        let mut nav = chest();
        let tab = key("tab");
        let at = |nav: &mut KeyNav, shift| match nav.key(&tab, shift, false) {
            Some(NavKey::Moved { at, .. }) => at,
            other => panic!("{other:?}"),
        };
        assert_eq!(at(&mut nav, false), (16.0, 26.0));
        assert_eq!(nav.focused(), Some(Target::Slot(0)));
        assert_eq!(at(&mut nav, false), (16.0, 92.0));
        assert_eq!(nav.focused(), Some(Target::Slot(27)));
        assert_eq!(at(&mut nav, false), (16.0, 150.0));
        assert_eq!(at(&mut nav, true), (16.0, 92.0));
        assert!(nav.leads());
    }

    #[test]
    fn enter_presses_and_releases_the_button_it_stands_for() {
        let mut nav = chest();
        let enter = key("enter");
        // Nothing focused, the mouse leads: Enter is the keys' but does nothing.
        assert_eq!(nav.key(&enter, false, false), Some(NavKey::Taken));
        assert_eq!(nav.released(&enter), None);
        nav.key(&key("down"), false, false);
        assert_eq!(
            nav.key(&enter, false, true),
            Some(NavKey::Press(MouseButtonKind::Right))
        );
        // Repeats while held are taken without a second press.
        assert_eq!(nav.key(&enter, false, true), Some(NavKey::Taken));
        // A held key drags along.
        assert!(matches!(
            nav.key(&key("right"), false, false),
            Some(NavKey::Moved { dragging: true, .. })
        ));
        assert_eq!(nav.released(&key("space")), None);
        assert_eq!(nav.released(&enter), Some(MouseButtonKind::Right));
    }

    #[test]
    fn the_mouse_leads_again_once_it_moves_7_pixels() {
        let mut nav = chest();
        assert!(nav.mouse_moved((100.0, 100.0)));
        nav.key(&key("tab"), false, false);
        assert_eq!(nav.cursor(), Some((16.0, 26.0)));
        assert!(!nav.mouse_moved((104.0, 104.0)));
        assert!(nav.leads());
        assert!(nav.mouse_moved((105.0, 105.0)));
        assert!(!nav.leads());
        assert_eq!(nav.cursor(), None);
        // A click hands over at once.
        nav.key(&key("tab"), false, false);
        assert_eq!(nav.mouse_button(), Some((105.0, 105.0)));
        assert_eq!(nav.mouse_button(), None);
    }

    #[test]
    fn other_keys_are_not_the_navigations() {
        let mut nav = chest();
        assert_eq!(nav.key(&key("e"), false, false), None);
        let mut empty = KeyNav::default();
        assert_eq!(empty.key(&key("tab"), false, false), None);
    }
}
