//! The focused node and what each group last had focused.

use std::collections::HashMap;
use std::hash::Hash;

use super::{Direction, GroupKey, NavMap, step};

/// Which node has the focus, kept over [`NavMap`] rebuilds by the nodes' ids.
#[derive(Clone, Debug, PartialEq)]
pub struct Focus<Id> {
    current: Option<Id>,
    /// Each group's last focused node, to come back to.
    memory: HashMap<GroupKey, Id>,
}

impl<Id> Default for Focus<Id> {
    fn default() -> Self {
        Self {
            current: None,
            memory: HashMap::new(),
        }
    }
}

impl<Id: Copy + Eq + Hash> Focus<Id> {
    #[must_use]
    pub fn current(&self) -> Option<Id> {
        self.current
    }

    /// Focuses `id` (a click on it, too: the keys go on from there).
    pub fn set(&mut self, map: &NavMap<Id>, id: Id) {
        if let Some(group) = map.group_of(id) {
            self.memory.insert(group.key.clone(), id);
            self.current = Some(id);
        }
    }

    pub fn clear(&mut self) {
        self.current = None;
    }

    /// After `map` was built again: the focus stays on its node if it is still
    /// there and on; otherwise it goes.
    pub fn sync(&mut self, map: &NavMap<Id>) {
        if self
            .current
            .is_some_and(|id| !map.node(id).is_some_and(|node| node.enabled))
        {
            self.current = None;
        }
        self.memory
            .retain(|_, id| map.node(*id).is_some_and(|node| node.enabled));
    }

    /// Tab (`backwards`: Shift+Tab) or a bumper: the next group's remembered
    /// node, or its first; around at the ends. Without focus, the first group
    /// (the last going backwards).
    pub fn tab(&mut self, map: &NavMap<Id>, backwards: bool) -> Option<Id> {
        let count = map.groups().len();
        if count == 0 {
            return None;
        }
        let start = self
            .current
            .and_then(|id| map.index_of(id))
            .map(|node| map.group_index(node));
        for step in 1..=count {
            let group = match (start, backwards) {
                (Some(start), false) => (start + step) % count,
                (Some(start), true) => (start + count * 2 - step) % count,
                (None, false) => step - 1,
                (None, true) => count - step,
            };
            if let Some(id) = self.entry(map, group) {
                self.set(map, id);
                return Some(id);
            }
        }
        None
    }

    /// The node to focus when `group` is entered.
    fn entry(&self, map: &NavMap<Id>, group: usize) -> Option<Id> {
        let key = &map.groups()[group].key;
        if let Some(&id) = self.memory.get(key)
            && map.node(id).is_some_and(|node| node.enabled)
        {
            return Some(id);
        }
        map.first_enabled(group).map(|node| map.nodes()[node].id)
    }

    /// An arrow: the nearest node that way in this group, else in any other.
    /// Without focus, the first group's entry. `None`: nothing that way.
    pub fn arrow(&mut self, map: &NavMap<Id>, dir: Direction) -> Option<Id> {
        let Some(from) = self.current.and_then(|id| map.index_of(id)) else {
            return self.tab(map, false);
        };
        let rect = map.nodes()[from].rect;
        let group = map.group_index(from);
        let candidates = |same: bool| {
            map.nodes()
                .iter()
                .enumerate()
                .filter(move |&(index, node)| {
                    index != from && node.enabled && (map.group_index(index) == group) == same
                })
                .map(|(index, node)| (index, node.rect))
        };
        let next = step::best(rect, dir, candidates(true))
            .or_else(|| step::best(rect, dir, candidates(false)))?;
        let id = map.nodes()[next].id;
        self.set(map, id);
        Some(id)
    }
}
