//! `mod-client:gui/text-field`: fields the main thread edits like vanilla's
//! `EditBox`; modules read and set them.

use miraculix::cast::Cast;

use crate::bindings::text_field;
use crate::runtime::state::HostState;
use crate::shared::{Field, lock};

impl text_field::Host for HostState {
    fn create(&mut self, spec: text_field::FieldSpec) -> u32 {
        let mut fields = lock(&self.shared.fields);
        fields.next += 1;
        let id = fields.next;
        fields.by_id.insert(
            id,
            Field {
                owner: self.module,
                hint: spec.hint,
                max_length: spec.max_length.saturating_as::<usize>().max(1),
                value: String::new(),
                focused: false,
                color: 0xFFE0_E0E0,
                set_by_module: 0,
            },
        );
        id
    }

    fn remove(&mut self, field: u32) {
        let module = self.module;
        lock(&self.shared.fields)
            .by_id
            .retain(|&id, f| id != field || f.owner != module);
    }

    fn value(&mut self, field: u32) -> String {
        self.with_field(field, |f| f.value.clone())
            .unwrap_or_default()
    }

    fn set_value(&mut self, field: u32, value: String) {
        self.with_field(field, |f| {
            f.value = value.chars().take(f.max_length).collect();
            f.set_by_module += 1;
        });
    }

    fn focus(&mut self, field: u32, focused: bool) {
        self.with_field(field, |f| {
            f.focused = focused;
            f.set_by_module += 1;
        });
    }

    fn set_color(&mut self, field: u32, color: u32) {
        self.with_field(field, |f| f.color = color);
    }

    fn set_hint(&mut self, field: u32, hint: String) {
        self.with_field(field, |f| f.hint = hint);
    }
}

impl HostState {
    /// `f` on this module's field `id`.
    fn with_field<R>(&self, id: u32, f: impl FnOnce(&mut Field) -> R) -> Option<R> {
        let mut fields = lock(&self.shared.fields);
        fields
            .by_id
            .get_mut(&id)
            .filter(|field| field.owner == self.module)
            .map(f)
    }
}
