//! Modules' text fields on the main thread: vanilla's `EditBox` editing
//! ([`TextInput`]), kept in step with what modules set.

use melon_gui::screen::TextEvent;
use melon_gui::widgets::text_input::{Edit, TextInput};
use rustc_hash::FxHashMap;

use crate::bindings::events::{Event, FieldChanged, FieldKey, Modifiers};
use crate::shared::{Shared, lock};

/// One field as the main thread edits it.
pub(crate) struct FieldUi {
    pub owner: usize,
    pub input: TextInput,
    pub focused: bool,
    pub hint: String,
    pub color: u32,
    /// The module's last `set_by_module` followed.
    seen: u64,
}

#[derive(Default)]
pub(crate) struct FieldInputs {
    pub by_id: FxHashMap<u32, FieldUi>,
}

impl FieldInputs {
    /// Takes up fields modules made, removed or set since the last call.
    pub(crate) fn sync(&mut self, shared: &Shared) {
        let fields = lock(&shared.fields);
        self.by_id.retain(|id, _| fields.by_id.contains_key(id));
        for (&id, field) in &fields.by_id {
            let ui = self.by_id.entry(id).or_insert_with(|| FieldUi {
                owner: field.owner,
                input: TextInput::new(field.max_length),
                focused: false,
                hint: String::new(),
                color: field.color,
                seen: 0,
            });
            ui.hint.clone_from(&field.hint);
            ui.color = field.color;
            if ui.seen != field.set_by_module {
                ui.seen = field.set_by_module;
                if ui.input.value() != field.value {
                    ui.input.set_value(&field.value);
                }
                ui.focused = field.focused;
            }
        }
    }

    /// The focused field, if any.
    pub(crate) fn focused(&self) -> Option<u32> {
        self.by_id
            .iter()
            .find(|(_, f)| f.focused)
            .map(|(&id, _)| id)
    }

    /// Focuses `id` alone; `None` leaves every field.
    pub(crate) fn focus(&mut self, shared: &Shared, id: Option<u32>) {
        let mut fields = lock(&shared.fields);
        for (&field, ui) in &mut self.by_id {
            ui.focused = Some(field) == id;
            if let Some(shared) = fields.by_id.get_mut(&field) {
                shared.focused = ui.focused;
            }
        }
    }

    /// Typing into the focused field; the events for its module, or
    /// `None` when no field has focus.
    pub(crate) fn type_text(
        &mut self,
        shared: &Shared,
        events: &[TextEvent],
        (key, modifiers): (Option<&str>, Modifiers),
    ) -> Option<(usize, Vec<Event>)> {
        let id = self.focused()?;
        let ui = self.by_id.get_mut(&id)?;
        let mut out = Vec::new();
        let mut changed = false;
        for event in events {
            if ui.input.handle(event) == Edit::Changed {
                changed = true;
            }
        }
        let passed_on = events.iter().any(|e| {
            matches!(
                e,
                TextEvent::Enter
                    | TextEvent::Up
                    | TextEvent::Down
                    | TextEvent::PageUp
                    | TextEvent::PageDown
                    | TextEvent::Tab { .. }
            )
        });
        if passed_on && let Some(key) = key {
            out.push(Event::FieldKey(FieldKey {
                field: id,
                key: key.to_owned(),
                modifiers,
            }));
        }
        if changed {
            let value = ui.input.value();
            if let Some(field) = lock(&shared.fields).by_id.get_mut(&id) {
                field.value.clone_from(&value);
            }
            out.insert(0, Event::FieldChanged(FieldChanged { field: id, value }));
        }
        Some((ui.owner, out))
    }
}
