//! Modules' panels on the main thread: drawn from the held lists every
//! frame, and the input they take decided at once, without asking WASM.

pub mod draw;
pub(crate) mod fields;
pub mod input;
pub(crate) mod prepared;
pub mod textures;

use std::sync::Arc;

use prepared::{Prepared, contains};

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
        self.taking_input().find_map(|s| {
            s.panel
                .regions
                .iter()
                .rev()
                .find(|r| (!scroll || r.scroll) && contains(prepared::bounds(&r.rect), mouse))
                .map(|r| (s.module, r.id))
        })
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
