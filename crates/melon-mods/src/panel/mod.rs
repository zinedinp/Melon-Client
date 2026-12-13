//! Modules' panels on the main thread: drawn from the held lists every
//! frame, and the input they take decided at once, without asking WASM.

pub mod draw;
pub(crate) mod fields;
pub mod input;
pub(crate) mod prepared;
mod progress;
#[cfg(test)]
mod tests;
pub mod textures;

use std::sync::Arc;

use input::{PanelNode, PanelPart};
use melon_gui::nav::{GroupHint, Node};
use melon_gui::widgets::Rect as NavRect;
use melon_world::item_model::KeyedStack;
use prepared::{Prepared, contains};

/// The region id of `hit` (a [`Panels::region_hit`]) for panel `index`.
pub(crate) fn hovered_in(hit: Option<(usize, u32)>, index: usize) -> Option<u32> {
    hit.filter(|&(at, _)| at == index).map(|(_, id)| id)
}

/// One module's panel on one layer, as shown now.
pub(crate) struct Shown {
    pub module: usize,
    /// 0 beside the menu, 1 over it.
    pub layer: usize,
    pub panel: Arc<Prepared>,
    /// What the module set, to see whether it changed.
    pub source: Arc<crate::bindings::panel::Content>,
}

/// The panels in draw order (beside first, then over); input goes the
/// other way round.
#[derive(Default)]
pub(crate) struct Panels {
    pub shown: Vec<Shown>,
    /// The shared revision they were taken at.
    pub revision: u64,
}

impl Panels {
    /// The modal panel on top, if any.
    pub(crate) fn modal(&self) -> Option<&Shown> {
        self.shown.iter().rev().find(|s| s.panel.modal)
    }

    /// The panels that may take input now: the modal one alone, else all, top first.
    pub(crate) fn taking_input(&self) -> impl Iterator<Item = &Shown> {
        let modal = self.modal().map(|s| (s.module, s.layer));
        self.shown
            .iter()
            .rev()
            .filter(move |s| modal.is_none_or(|m| m == (s.module, s.layer)))
    }

    /// The region under `mouse`: its module and id.
    pub(crate) fn region_at(&self, mouse: (f32, f32), scroll: bool) -> Option<(usize, u32)> {
        self.region_hit(mouse, scroll)
            .map(|(index, id)| (self.shown[index].module, id))
    }

    /// The region a click at `mouse` goes to: its panel's index in `shown` and its id.
    pub(crate) fn region_hit(&self, mouse: (f32, f32), scroll: bool) -> Option<(usize, u32)> {
        let modal = self.modal().map(|s| (s.module, s.layer));
        self.shown
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, s)| modal.is_none_or(|m| m == (s.module, s.layer)))
            .find_map(|(index, s)| {
                s.panel
                    .regions
                    .iter()
                    .rev()
                    .find(|r| (!scroll || r.scroll) && contains(prepared::bounds(&r.rect), mouse))
                    .map(|r| (index, r.id))
            })
    }

    /// The stack of a shown item op under `mouse`, top panel first.
    pub(crate) fn stack_at(&self, mouse: (f32, f32), cycle: u32) -> Option<&KeyedStack> {
        let hit = self.region_hit(mouse, false);
        let modal = self.modal().map(|s| (s.module, s.layer));
        self.shown
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, s)| modal.is_none_or(|m| m == (s.module, s.layer)))
            .find_map(|(index, s)| s.panel.stack_at(mouse, cycle, hovered_in(hit, index)))
    }

    /// What the keys can focus on the panels taking input ([`crate::ClientMods::nav_nodes`]).
    pub(crate) fn nav_nodes(&self) -> Vec<Node<PanelNode>> {
        let modal = self.modal().map(|s| (s.module, s.layer));
        let mut nodes = Vec::new();
        for shown in self
            .shown
            .iter()
            .filter(|s| modal.is_none_or(|m| m == (s.module, s.layer)))
        {
            let node = |part| PanelNode {
                module: shown.module,
                layer: shown.layer,
                part,
            };
            for region in shown.panel.regions.iter().filter(|r| !r.nav_skip) {
                let group = region
                    .nav
                    .as_ref()
                    .map_or(GroupHint::Auto, |nav| GroupHint::Named {
                        name: format!("{}:{}", shown.module, nav.name),
                        order: nav.order,
                    });
                let r = &region.rect;
                nodes.push(Node::new(
                    node(PanelPart::Region(region.id)),
                    NavRect::new(r.x, r.y, r.width, r.height),
                    group,
                ));
            }
            for op in &shown.panel.ops {
                if let prepared::Op::Field {
                    field,
                    rect: [x, y, w, h],
                } = *op
                {
                    nodes.push(Node::new(
                        node(PanelPart::Field(field)),
                        NavRect::new(x, y, w, h),
                        GroupHint::Auto,
                    ));
                }
            }
        }
        nodes
    }

    /// Whether a modal panel on top takes the menu's place.
    pub(crate) fn hides_menu(&self) -> bool {
        self.modal().is_some_and(|s| s.panel.hides_menu)
    }

    /// The field under `mouse`.
    pub(crate) fn field_at(&self, mouse: (f32, f32)) -> Option<(u32, prepared::Bounds)> {
        self.taking_input().find_map(|s| {
            s.panel.ops.iter().rev().find_map(|op| match op {
                prepared::Op::Field { field, rect } if contains(*rect, mouse) => {
                    Some((*field, *rect))
                }
                _ => None,
            })
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
}
