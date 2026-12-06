//! `item` and `items`: item slots in a grid, with counts.

use crate::hud::item_slot::ItemPainter;
use crate::text::StyledText;
use melon_base::gfx::quad::DrawList;
use melon_world::item_model::{KeyedStack, StackKey};
use melon_world::look::element::ItemRef;
use miraculix::cast::Cast;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;

/// A slot's size; items are 16 pixels with a pixel around.
const SLOT: f32 = 18.0;

/// Items laid out `columns` wide.
pub(super) struct Grid {
    stacks: Vec<(KeyedStack, Option<StyledText>)>,
    columns: usize,
}

impl Grid {
    /// `None` when no item is known.
    pub(super) fn new(items: &[ItemRef], columns: u32) -> Option<Self> {
        let stacks: Vec<_> = items
            .iter()
            .filter_map(|item| {
                let kind = Item::from_registry_key(&item.id)?;
                let count = (item.count > 1).then(|| StyledText::plain(&short_count(item.count)));
                Some((KeyedStack::new(ItemStack::new(1, kind)), count))
            })
            .collect();
        (!stacks.is_empty()).then(|| Self {
            stacks,
            columns: columns.max(1).saturating_as(),
        })
    }

    fn shape(&self) -> (usize, usize) {
        let columns = self.columns.min(self.stacks.len());
        (columns, self.stacks.len().div_ceil(columns))
    }

    pub(super) fn width(&self) -> f32 {
        self.shape().0.nearest_as::<f32>() * SLOT - 2.0
    }

    pub(super) fn height(&self) -> f32 {
        self.shape().1.nearest_as::<f32>() * SLOT - 2.0
    }

    pub(super) fn visit_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) -> bool {
        self.stacks.iter().all(|(stack, _)| visit(stack))
    }

    pub(super) fn draw(&self, draw_list: &mut DrawList, painter: ItemPainter, (x, y): (f32, f32)) {
        let columns = self.shape().0;
        for (i, (stack, count)) in self.stacks.iter().enumerate() {
            let cell_x = x + (i % columns).nearest_as::<f32>() * SLOT;
            let cell_y = y + (i / columns).nearest_as::<f32>() * SLOT;
            painter.stack_with_count(draw_list, stack, cell_x, cell_y, count.clone());
        }
    }
}

/// A count short enough for a slot: `64`, `1.7k`, `12k`, `3.4M`.
fn short_count(count: u32) -> String {
    let short = |value: f64, unit: &str| {
        if value < 10.0 {
            format!("{:.1}{unit}", (value * 10.0).floor() / 10.0)
        } else {
            format!("{}{unit}", value.floor())
        }
    };
    match count {
        0..1000 => count.to_string(),
        1000..1_000_000 => short(f64::from(count) / 1000.0, "k"),
        _ => short(f64::from(count) / 1_000_000.0, "M"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_stay_short() {
        assert_eq!(short_count(64), "64");
        assert_eq!(short_count(1728), "1.7k");
        assert_eq!(short_count(12_345), "12k");
        assert_eq!(short_count(3_400_000), "3.4M");
    }
}
