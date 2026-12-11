//! `mod-client:gui/text`: measuring and translating in the client's font and language.

use crate::bindings::text;
use crate::runtime::state::HostState;
use crate::shared::lock;

impl text::Host for HostState {
    fn width(&mut self, text: String) -> f32 {
        let widths = self.shared.snapshot().widths;
        let mut missing = Vec::new();
        let width = widths.width(&text, &mut missing);
        if !missing.is_empty() {
            // The main thread measures them and sends `language` to lay out again.
            lock(&self.shared.missing_widths).extend(missing);
        }
        width
    }

    fn translate(&mut self, key: String, args: Vec<String>) -> String {
        let Some(lang) = self.shared.snapshot().lang else {
            return key;
        };
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        lang.format_dynamic(&key, &args)
    }

    fn advanced_tooltips(&mut self) -> bool {
        melon_gui::hud::item_slot::advanced_tooltips()
    }

    fn language(&mut self) -> String {
        self.shared.snapshot().lang.map_or_else(
            || "en_us".to_owned(),
            |lang| lang.language.code().to_owned(),
        )
    }
}
