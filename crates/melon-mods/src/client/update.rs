//! [`ClientMods::update`]: the game's state into the snapshot modules read,
//! and the events for what changed.

use std::sync::Arc;

use melon_gui::text::widths::WidthTable;

use super::{ClientMods, ClientState, game_mode, menu_info};
use crate::bindings::events::Event;
use crate::bindings::types::Size;
use crate::host::items::stack::to_wit;
use crate::shared::{Snapshot, lock};

impl ClientMods {
    /// Puts `state` in the snapshot and queues what changed.
    pub fn update(&mut self, state: &ClientState) {
        if !self.running() {
            return;
        }
        let mut events = Vec::new();
        let mut language = false;
        let catalog = melon_gui::item_index::revision();
        let mut snapshot = self.shared.snapshot();
        let mut changed = false;
        if catalog != self.sent.catalog || snapshot.widths.is_empty() {
            self.sent.catalog = catalog;
            snapshot.lang = Some(Arc::new(state.lang.clone()));
            self.widths = Arc::new(WidthTable::of(state.font));
            snapshot.widths = self.widths.clone();
            changed = true;
            language = true;
        }
        let missing: Vec<char> = lock(&self.shared.missing_widths).drain().collect();
        if !missing.is_empty() {
            let mut widths = (*self.widths).clone();
            widths.add(state.font, missing);
            self.widths = Arc::new(widths);
            snapshot.widths = self.widths.clone();
            changed = true;
            language = true;
        }
        if language {
            events.push(Event::Language);
        }
        if self.sent.book != Some(state.book.revision()) {
            let first = self.sent.book.is_none();
            self.sent.book = Some(state.book.revision());
            snapshot.book = Arc::new(state.book.clone());
            changed = true;
            if !first {
                events.push(Event::Recipes);
            }
        }
        if self.sent.commands != Some(state.commands_key) {
            self.sent.commands = Some(state.commands_key);
            snapshot.commands = Arc::new((state.commands)().into_iter().collect());
            changed = true;
        }
        changed |= self.update_stacks(state, &mut snapshot);
        let mode = game_mode(state.mode);
        if snapshot.mode != mode {
            snapshot.mode = mode;
            changed = true;
        }
        if *snapshot.binds != *state.binds {
            snapshot.binds = Arc::new(state.binds.clone());
            changed = true;
        }
        let moved = self.sent.size != state.size || self.sent.gui_scale != state.gui_scale;
        if self.sent.menu != state.menu || (state.menu.is_some() && moved) {
            snapshot.menu = state
                .menu
                .as_ref()
                .map(|m| menu_info(m, state.size, state.gui_scale));
            changed = true;
            events.push(match &snapshot.menu {
                Some(info) => Event::Menu(info.clone()),
                None => Event::MenuClosed,
            });
            if state.menu.is_none() {
                self.fields.focus(&self.shared, None);
            }
            self.sent.menu.clone_from(&state.menu);
            self.sent.gui_scale = state.gui_scale;
        }
        if self.sent.size != state.size {
            self.sent.size = state.size;
            events.push(Event::Resized(Size {
                width: state.size.0,
                height: state.size.1,
            }));
        }
        if changed {
            *self
                .shared
                .snapshot
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = snapshot;
        }
        for event in &events {
            self.broadcast(event);
        }
        self.config_events();
    }

    /// The main slots, the open menu's and the carried stack into
    /// `snapshot`; whether any changed.
    fn update_stacks(&mut self, state: &ClientState, snapshot: &mut Snapshot) -> bool {
        let mut changed = false;
        let main: Vec<_> = state.main.iter().map(to_wit).collect();
        if self.sent.main != main {
            self.sent.main = main;
            snapshot.main = state.main.into();
            changed = true;
        }
        let menu_slots: Vec<_> = state.menu_slots.iter().map(to_wit).collect();
        if self.sent.menu_slots != menu_slots {
            self.sent.menu_slots = menu_slots;
            snapshot.menu_slots = state.menu_slots.into();
            changed = true;
        }
        let carried = (!state.carried.is_empty()).then(|| to_wit(state.carried));
        if self.sent.carried != carried {
            self.sent.carried = carried;
            snapshot.carried = (!state.carried.is_empty()).then(|| Arc::new(state.carried.clone()));
            changed = true;
        }
        changed
    }

    /// `config` for each module whose mod's values changed.
    fn config_events(&mut self) {
        for (module, spec) in self.specs.iter().enumerate() {
            let values = pumpkin_mod::live::values(&spec.id);
            let Some(sent) = self.sent.config.get_mut(module) else {
                continue;
            };
            if *sent != values {
                let first = sent.is_none();
                *sent = values;
                if !first && let Some(pending) = self.pending.get_mut(module) {
                    pending.push(Event::Config);
                }
            }
        }
    }
}
