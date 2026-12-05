//! `RecipeToast`: "New Recipe(s) Unlocked!", cycling through the recipes' results.

use pumpkin_data::item_stack::ItemStack;

use miraculix::cast::Cast;

use super::{Toast, ToastContext, ToastDraw, ToastKind, ToastManager, Visibility, text_paint};
use crate::text::{self, StyledText};
use melon_world::item_model::StackKey;
use melon_world::recipes::RecipeDisplay;

/// `RecipeToast.DISPLAY_TIME`.
const DISPLAY_TIME: f64 = 5000.0;
/// The title's colour (`-11534256`).
const TITLE_COLOR: [f32; 3] = [80.0 / 255.0, 0.0, 80.0 / 255.0];

/// `RecipeToast.Entry`.
struct Entry {
    station: ItemStack,
    result: ItemStack,
}

/// `RecipeToast`.
pub struct RecipeToast {
    entries: Vec<Entry>,
    last_changed: i64,
    changed: bool,
    wanted: Visibility,
    shown: usize,
}

impl RecipeToast {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            last_changed: 0,
            changed: false,
            wanted: Visibility::Hide,
            shown: 0,
        }
    }

    fn push(&mut self, station: ItemStack, result: ItemStack) {
        self.entries.push(Entry { station, result });
        self.changed = true;
    }

    /// `addOrUpdate`: the recipe joins the toast showing or queued, else a
    /// new one, as its station and result's first stacks (`resolveForFirstStack`).
    pub fn add_display(toasts: &mut ToastManager, display: &RecipeDisplay) {
        let first = |slot: &melon_world::recipes::SlotDisplay| {
            slot.first().unwrap_or_else(melon_world::inventory::empty)
        };
        Self::add_or_update(toasts, first(display.station()), first(display.result()));
    }

    /// `addOrUpdate` with the stacks already resolved.
    pub fn add_or_update(toasts: &mut ToastManager, station: ItemStack, result: ItemStack) {
        if let Some(toast) = toasts.find_mut::<Self>(|_| true) {
            toast.push(station, result);
            return;
        }
        let mut toast = Self::new();
        toast.push(station, result);
        toasts.add(toast);
    }
}

impl Toast for RecipeToast {
    fn kind(&self) -> ToastKind {
        ToastKind::Recipe
    }

    fn update(&mut self, ctx: &ToastContext, fully_visible_for: i64) {
        if self.changed {
            self.last_changed = fully_visible_for;
            self.changed = false;
        }
        let display = DISPLAY_TIME * ctx.display_time;
        let since = (fully_visible_for - self.last_changed).nearest_as::<f64>();
        self.wanted = if self.entries.is_empty() || since >= display {
            Visibility::Hide
        } else {
            Visibility::Show
        };
        let count = self.entries.len().nearest_as::<f64>();
        self.shown = if self.entries.is_empty() {
            0
        } else {
            let each = (display / count).max(1.0);
            ((fully_visible_for.nearest_as::<f64>() / each) % count).saturating_as::<usize>()
        };
    }

    fn wanted_visibility(&self) -> Visibility {
        self.wanted
    }

    fn draw(&self, out: &mut ToastDraw, x: f32, y: f32, _fully_visible_for: i64) {
        out.gui.toasts.recipe.draw(out.list, x, y, 160.0, 32.0);
        let gui = out.gui;
        let title = StyledText::plain(out.lang.get("recipe.toast.title"));
        let description = StyledText::plain(out.lang.get("recipe.toast.description"));
        text::draw(
            out.list,
            &text_paint(gui, TITLE_COLOR),
            &title,
            x + 30.0,
            y + 7.0,
        );
        text::draw(
            out.list,
            &text_paint(gui, [0.0; 3]),
            &description,
            x + 30.0,
            y + 18.0,
        );
        let (Some(items), Some(entry)) = (out.items, self.entries.get(self.shown)) else {
            return;
        };
        // The station at 0.6 scale, at (3, 3) scaled.
        items.icon_rect(out.list, &entry.station, x + 1.8, y + 1.8, 9.6, 9.6);
        items.icon(out.list, &entry.result, x + 8.0, y + 8.0);
    }

    fn visit_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) {
        for entry in &self.entries {
            if !visit(&entry.station) || !visit(&entry.result) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::font::Font;

    fn stack(item: &'static pumpkin_data::item::Item) -> ItemStack {
        ItemStack::new(1, item)
    }

    #[test]
    fn recipes_join_one_toast_and_take_turns() {
        use pumpkin_data::item::Item;
        let mut toasts = ToastManager::new();
        toasts.set_setting(melon_settings::options::ToastSetting::All);
        RecipeToast::add_or_update(
            &mut toasts,
            stack(&Item::CRAFTING_TABLE),
            stack(&Item::STICK),
        );
        RecipeToast::add_or_update(&mut toasts, stack(&Item::FURNACE), stack(&Item::GLASS));
        let toast = toasts.find_mut::<RecipeToast>(|_| true).unwrap();
        assert_eq!(toast.entries.len(), 2);
        let font = Font::from_bitmaps(crate::text::font::GlyphMap::default(), Vec::new());
        let ctx = ToastContext {
            font: &font,
            display_time: 1.0,
        };
        toast.update(&ctx, 0);
        assert_eq!((toast.shown, toast.wanted), (0, Visibility::Show));
        toast.update(&ctx, 2500);
        assert_eq!(toast.shown, 1);
        toast.update(&ctx, 5000);
        assert_eq!(toast.wanted, Visibility::Hide);
    }

    #[test]
    fn restricted_shows_no_recipes() {
        use pumpkin_data::item::Item;
        let mut toasts = ToastManager::new();
        RecipeToast::add_or_update(
            &mut toasts,
            stack(&Item::CRAFTING_TABLE),
            stack(&Item::STICK),
        );
        assert!(toasts.find_mut::<RecipeToast>(|_| true).is_none());
    }

    #[test]
    fn a_display_shows_its_stations_and_results_first_stacks() {
        use melon_world::recipes::SlotDisplay;
        use melon_world::recipes::vanilla_display::Stonecutter;
        use pumpkin_data::item::Item;
        let mut toasts = ToastManager::new();
        toasts.set_setting(melon_settings::options::ToastSetting::All);
        let display = RecipeDisplay::new(Stonecutter {
            input: SlotDisplay::item(&Item::STONE),
            result: SlotDisplay::item(&Item::STONE_SLAB),
            station: SlotDisplay::empty(),
        });
        RecipeToast::add_display(&mut toasts, &display);
        let toast = toasts.find_mut::<RecipeToast>(|_| true).unwrap();
        assert!(toast.entries[0].station.is_empty(), "no station: empty");
        assert_eq!(toast.entries[0].result.item.id, Item::STONE_SLAB.id);
    }
}
