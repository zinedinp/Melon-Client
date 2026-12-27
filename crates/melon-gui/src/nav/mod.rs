//! Keyboard and controller navigation over a GUI's parts (26.4's gameplay screen
//! navigation, done differently): a screen lists what can be focused as [`Node`]s,
//! [`NavMap::build`] sorts them into groups, and [`Focus`] moves through them.
//!
//! Vanilla makes every slot a widget and gives each a `Slot.Section` by hand in
//! every menu; a section is a group, its tab group (`AbstractContainerScreen`'s
//! `*_TAB_GROUP`) the order. Here a node says as much as it knows:
//! - a [`Role`] when its place in a menu is known (the menu layout's builders, the
//!   container kind), which gives it vanilla's group and order;
//! - a [`GroupHint::Named`] group when a mod declares one;
//! - nothing, and it joins the nodes of its size next to it ([`group`]), the group
//!   placed in reading order after the known ones.
//!
//! Arrows move by geometry, inside the group first, then across
//! (`ContainerEventHandler.nextFocusPathInDirection`); Tab and the controller's
//! bumpers go from group to group, back to the node last focused there (vanilla
//! starts each group over).
//!
//! The menus' screens list nothing: their widgets say where they are as they are
//! drawn, and a controller goes over those ([`MenuNav`]).

mod carried;
mod focus;
mod group;
mod keys;
mod menu;
mod step;
mod stick;
#[cfg(test)]
mod tests;

use std::hash::Hash;

use crate::widgets::Rect;

pub use carried::CarriedAnim;
pub use focus::Focus;
pub use keys::{KeyNav, MOUSE_ANCHOR, NavKey, direction, is_press};
pub use menu::{MenuNav, MenuStep, Slide, Target};
pub use stick::StickArrows;

/// An arrow, a stick or a d-pad direction (`ScreenDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Up, Self::Down, Self::Left, Self::Right];

    /// The arrow key's name (`InputConstants`), which a controller's d-pad and stick
    /// stand for in menus.
    #[must_use]
    pub const fn key_name(self) -> &'static str {
        match self {
            Self::Up => "key.keyboard.up",
            Self::Down => "key.keyboard.down",
            Self::Left => "key.keyboard.left",
            Self::Right => "key.keyboard.right",
        }
    }
}

/// What a node is in a menu (`Slot.Section`, and the places vanilla gives the
/// menus' button lists), in vanilla's tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// `RECIPE_BOOK_TAB_GROUP`: the recipe book and its button.
    RecipeBook,
    /// `EQUIPMENT`: armor, offhand, a mount's saddle and body.
    Equipment,
    /// `CONTAINER`: a chest's (hopper's, dispenser's, mount's chest) slots.
    Container,
    /// `BEFORE_INPUT_TAB_GROUP`: the merchant's trades, the beacon's powers.
    BeforeInput,
    /// `INPUT`, `SECOND_INPUT`, `FUEL`.
    Input,
    SecondInput,
    Fuel,
    /// `BETWEEN_INPUT_OUTPUT_TAB_GROUP`: the stonecutter's recipes, the loom's
    /// patterns, the enchanting options, the beacon's confirm and cancel.
    BetweenInputOutput,
    /// `RESULT`.
    Result,
    /// `AFTER_RESULT_TAB_GROUP`: the inventory's recipe book button.
    AfterResult,
    /// `INVENTORY`, `HOTBAR` (and the creative destroy slot after it).
    Inventory,
    Hotbar,
}

impl Role {
    /// `AbstractContainerScreen`'s `*_TAB_GROUP`.
    #[must_use]
    pub const fn order(self) -> i32 {
        match self {
            Self::RecipeBook => 0,
            Self::Equipment => 1,
            Self::Container => 2,
            Self::BeforeInput => 3,
            Self::Input => 4,
            Self::SecondInput => 5,
            Self::Fuel => 6,
            Self::BetweenInputOutput => 7,
            Self::Result => 8,
            Self::AfterResult => 9,
            Self::Inventory => 10,
            Self::Hotbar => 11,
        }
    }
}

/// Which group a node goes in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GroupHint {
    /// Unknown: grouped with its neighbours of the same size.
    Auto,
    /// A menu's part, in vanilla's order. `part` tells apart groups of one role
    /// (the beacon's power buttons each are their own stop).
    Role { role: Role, part: u16 },
    /// Declared by a mod: nodes of one name are one group, `order` places it
    /// among the others (the roles' orders are 0 to 11).
    Named { name: String, order: i32 },
}

impl GroupHint {
    /// The group of `role`'s nodes.
    #[must_use]
    pub const fn role(role: Role) -> Self {
        Self::Role { role, part: 0 }
    }
}

/// Something that can be focused: where it is and which group it goes in.
#[derive(Clone, Debug, PartialEq)]
pub struct Node<Id> {
    pub id: Id,
    pub rect: Rect,
    pub group: GroupHint,
    /// Shown but off (`isActive`): skipped by the arrows, Tab and the bumpers.
    pub enabled: bool,
}

impl<Id> Node<Id> {
    #[must_use]
    pub fn new(id: Id, rect: Rect, group: GroupHint) -> Self {
        Self {
            id,
            rect,
            group,
            enabled: true,
        }
    }

    /// The same node under another id, as a screen of several parts names its nodes.
    #[must_use]
    pub fn map_id<T>(self, f: impl FnOnce(Id) -> T) -> Node<T> {
        Node {
            id: f(self.id),
            rect: self.rect,
            group: self.group,
            enabled: self.enabled,
        }
    }
}

/// One stop of Tab: nodes, in the order they were listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// What it was made from; an automatic group is numbered by its first node.
    pub key: GroupKey,
    /// Where Tab finds it: groups are sorted by this, then by their position.
    pub order: i32,
    /// Indices into [`NavMap::nodes`].
    pub nodes: Vec<usize>,
    /// All its nodes.
    pub bounds: Rect,
}

/// A group's identity, kept over rebuilds for [`Focus`]' memory.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GroupKey {
    Role {
        role: Role,
        part: u16,
    },
    Named(String),
    /// Automatic: the index of its first node in the list given.
    Auto(usize),
}

/// The nodes of a screen and their groups, in Tab order.
#[derive(Clone, Debug, PartialEq)]
pub struct NavMap<Id> {
    nodes: Vec<Node<Id>>,
    groups: Vec<Group>,
    /// Each node's group.
    group_of: Vec<usize>,
}

impl<Id> Default for NavMap<Id> {
    fn default() -> Self {
        Self {
            nodes: Vec::new(),
            groups: Vec::new(),
            group_of: Vec::new(),
        }
    }
}

impl<Id: Copy + Eq + Hash> NavMap<Id> {
    /// Groups `nodes` (see the module docs).
    #[must_use]
    pub fn build(nodes: Vec<Node<Id>>) -> Self {
        let groups = group::groups(&nodes);
        let mut group_of = vec![0; nodes.len()];
        for (index, group) in groups.iter().enumerate() {
            for &node in &group.nodes {
                group_of[node] = index;
            }
        }
        Self {
            nodes,
            groups,
            group_of,
        }
    }

    #[must_use]
    pub fn nodes(&self) -> &[Node<Id>] {
        &self.nodes
    }

    /// The groups in Tab order.
    #[must_use]
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// `id`'s index in [`Self::nodes`].
    #[must_use]
    pub fn index_of(&self, id: Id) -> Option<usize> {
        self.nodes.iter().position(|node| node.id == id)
    }

    #[must_use]
    pub fn node(&self, id: Id) -> Option<&Node<Id>> {
        self.index_of(id).map(|index| &self.nodes[index])
    }

    /// The group `id` is in.
    #[must_use]
    pub fn group_of(&self, id: Id) -> Option<&Group> {
        self.index_of(id)
            .map(|index| &self.groups[self.group_of[index]])
    }

    /// The group at `index` of [`Self::groups`] holding node `node`.
    fn group_index(&self, node: usize) -> usize {
        self.group_of[node]
    }

    /// The first node of `group` that can be focused.
    fn first_enabled(&self, group: usize) -> Option<usize> {
        self.groups[group]
            .nodes
            .iter()
            .copied()
            .find(|&node| self.nodes[node].enabled)
    }
}
