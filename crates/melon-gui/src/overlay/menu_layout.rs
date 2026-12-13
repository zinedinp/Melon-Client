//! Where a container screen's panel, slots and labels are.

use miraculix::cast::Cast;

use crate::nav::{GroupHint, Node, Role};
use crate::widgets::Rect;

/// A slot's pitch: 16 pixels of item and a 2-pixel frame.
pub(crate) const SLOT_PITCH: f32 = 18.0;
/// The item area of a slot.
pub(crate) const SLOT_SIZE: f32 = 16.0;

/// A horizontal strip of the panel's sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Strip {
    pub y: f32,
    pub v: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuLayout {
    width: f32,
    height: f32,
    left: f32,
    top: f32,
    /// Top-left of each slot's item area, relative to the panel, by menu slot.
    slots: Vec<(f32, f32)>,
    /// Each slot's group for the keys (`Slot.Section`), by menu slot.
    groups: Vec<GroupHint>,
    /// The group the next slots go in.
    next_group: GroupHint,
    strips: Vec<Strip>,
    title: (f32, f32),
    /// Whether the title is centred on the panel instead of at `title.0`.
    title_centered: bool,
    /// Whether the screen leaves the title out (the beacon has none).
    title_hidden: bool,
    inventory_label: Option<(f32, f32)>,
    /// The size of the sheet the panel is cut from.
    sheet: (f32, f32),
}

impl MenuLayout {
    /// A `width` x `height` panel drawn from the sheet's top-left.
    pub(crate) fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            left: 0.0,
            top: 0.0,
            slots: Vec::new(),
            groups: Vec::new(),
            next_group: GroupHint::Auto,
            strips: vec![Strip {
                y: 0.0,
                v: 0.0,
                height,
            }],
            title: (8.0, 6.0),
            title_centered: false,
            title_hidden: false,
            inventory_label: None,
            sheet: (256.0, 256.0),
        }
    }

    /// Draws the panel from these strips of the sheet instead of one piece.
    pub(crate) fn strips(mut self, strips: Vec<Strip>) -> Self {
        self.strips = strips;
        self
    }

    pub(crate) fn title_at(mut self, x: f32, y: f32) -> Self {
        self.title = (x, y);
        self
    }

    /// Centres the title on the panel (`(imageWidth - width) / 2`).
    pub(crate) fn centered_title(mut self) -> Self {
        self.title_centered = true;
        self
    }

    /// No title: the screen draws its own, or none.
    pub(crate) fn without_title(mut self) -> Self {
        self.title_hidden = true;
        self
    }

    /// The panel is cut from a `width` x `height` sheet instead of 256x256.
    pub(crate) fn on_sheet(mut self, width: f32, height: f32) -> Self {
        self.sheet = (width, height);
        self
    }

    /// The "Inventory" label at vanilla's `(8, imageHeight - 94)`.
    pub(crate) fn inventory_label(self) -> Self {
        self.inventory_label_at(8.0)
    }

    /// The "Inventory" label at `(x, imageHeight - 94)`.
    pub(crate) fn inventory_label_at(mut self, x: f32) -> Self {
        self.inventory_label = Some((x, self.height - 94.0));
        self
    }

    /// The next slots are `role`'s (`Slot.Section`); without a role they group
    /// with their neighbours.
    pub(crate) fn role(mut self, role: Role) -> Self {
        self.next_group = GroupHint::role(role);
        self
    }

    /// The next slot.
    pub(crate) fn slot(mut self, x: f32, y: f32) -> Self {
        self.slots.push((x, y));
        self.groups.push(self.next_group.clone());
        self
    }

    /// The next `columns` x `rows` slots, row by row from `(x, y)`.
    pub(crate) fn grid(mut self, x: f32, y: f32, columns: usize, rows: usize) -> Self {
        for row in 0..rows {
            for column in 0..columns {
                self.slots.push((
                    x + column.nearest_as::<f32>() * SLOT_PITCH,
                    y + row.nearest_as::<f32>() * SLOT_PITCH,
                ));
                self.groups.push(self.next_group.clone());
            }
        }
        self
    }

    /// `AbstractContainerMenu.addStandardInventorySlots`.
    pub(crate) fn player_inventory(self, x: f32, y: f32) -> Self {
        self.role(Role::Inventory)
            .grid(x, y, 9, 3)
            .role(Role::Hotbar)
            .grid(x, y + 58.0, 9, 1)
    }

    /// Centres the panel on a `width` x `height` GUI (`leftPos`, `topPos`).
    pub(crate) fn place(&mut self, width: f32, height: f32) {
        self.left = ((width - self.width) / 2.0).floor();
        self.top = ((height - self.height) / 2.0).floor();
    }

    /// [`Self::place`], with the panel's left edge at `left` (a recipe book beside it).
    pub(crate) fn place_at(&mut self, left: f32, height: f32) {
        self.left = left;
        self.top = ((height - self.height) / 2.0).floor();
    }

    /// `[left, top, right, bottom]` of the panel.
    pub(crate) fn rect(&self) -> [f32; 4] {
        [
            self.left,
            self.top,
            self.left + self.width,
            self.top + self.height,
        ]
    }

    pub(crate) fn left(&self) -> f32 {
        self.left
    }

    pub(crate) fn top(&self) -> f32 {
        self.top
    }

    pub(crate) fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    pub(crate) fn strip_list(&self) -> &[Strip] {
        &self.strips
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    /// The sheet the panel is cut from.
    pub(crate) fn sheet_size(&self) -> (f32, f32) {
        self.sheet
    }

    /// Whether the layout shows the container's title itself.
    pub(crate) fn shows_title(&self) -> bool {
        !self.title_hidden
    }

    /// Where a title `text_width` wide goes on screen.
    pub(crate) fn title_origin(&self, text_width: f32) -> (f32, f32) {
        let x = if self.title_centered {
            ((self.width - text_width) / 2.0).floor()
        } else {
            self.title.0
        };
        (self.left + x, self.top + self.title.1)
    }

    /// Where the "Inventory" label goes on screen, if it has one.
    pub(crate) fn inventory_label_origin(&self) -> Option<(f32, f32)> {
        self.inventory_label
            .map(|(x, y)| (self.left + x, self.top + y))
    }

    /// Slot `slot`'s position relative to the panel.
    pub(crate) fn slot_position(&self, slot: usize) -> Option<(f32, f32)> {
        self.slots.get(slot).copied()
    }

    /// Top-left of slot `slot`'s item area on screen.
    pub(crate) fn slot_origin(&self, slot: usize) -> Option<(f32, f32)> {
        self.slot_position(slot)
            .map(|(x, y)| (self.left + x, self.top + y))
    }

    /// Every slot with its top-left on screen.
    pub(crate) fn slot_origins(&self) -> impl Iterator<Item = (usize, (f32, f32))> + '_ {
        (0..self.slots.len()).filter_map(|slot| Some((slot, self.slot_origin(slot)?)))
    }

    /// The first `count` slots as nodes for the keys, their item area relative to
    /// the panel.
    pub(crate) fn nav_nodes(&self, count: usize) -> impl Iterator<Item = Node<usize>> + '_ {
        self.slots
            .iter()
            .take(count)
            .enumerate()
            .map(|(slot, &(x, y))| {
                Node::new(
                    slot,
                    Rect::new(x, y, SLOT_SIZE, SLOT_SIZE),
                    self.groups[slot].clone(),
                )
            })
    }

    /// `slot`'s group for the keys.
    #[cfg(test)]
    pub(crate) fn group(&self, slot: usize) -> Option<&GroupHint> {
        self.groups.get(slot)
    }

    /// `AbstractContainerScreen.getHoveredSlot`.
    pub(crate) fn slot_at(&self, (mx, my): (f32, f32)) -> Option<usize> {
        self.slot_origins().find_map(|(slot, (x, y))| {
            (mx >= x - 1.0 && mx < x + SLOT_SIZE + 1.0 && my >= y - 1.0 && my < y + SLOT_SIZE + 1.0)
                .then_some(slot)
        })
    }

    /// `hasClickedOutside`: off the panel.
    pub(crate) fn outside(&self, (mx, my): (f32, f32)) -> bool {
        mx < self.left
            || my < self.top
            || mx >= self.left + self.width
            || my >= self.top + self.height
    }

    /// The slots whose item area doesn't lie inside the panel.
    #[cfg(test)]
    pub(crate) fn slots_outside_panel(&self) -> Vec<usize> {
        self.slots
            .iter()
            .enumerate()
            .filter(|&(_, &(x, y))| {
                x < 0.0 || y < 0.0 || x + SLOT_SIZE > self.width || y + SLOT_SIZE > self.height
            })
            .map(|(slot, _)| slot)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standard_inventory_puts_the_hotbar_58_below() {
        let layout = MenuLayout::new(176.0, 166.0).player_inventory(8.0, 84.0);
        assert_eq!(layout.len(), 36);
        assert_eq!(layout.slot_position(0), Some((8.0, 84.0)));
        assert_eq!(layout.slot_position(26), Some((152.0, 120.0)));
        assert_eq!(layout.slot_position(27), Some((8.0, 142.0)));
        assert_eq!(layout.slots_outside_panel(), [] as [usize; 0]);
    }

    #[test]
    fn the_mouse_finds_a_slot_by_its_frame() {
        let mut layout = MenuLayout::new(176.0, 166.0).slot(8.0, 8.0);
        layout.place(276.0, 266.0);
        assert_eq!(layout.slot_at((57.0, 57.0)), Some(0));
        assert_eq!(layout.slot_at((74.0, 58.0)), Some(0));
        assert_eq!(layout.slot_at((75.0, 58.0)), None);
        assert!(layout.outside((49.0, 60.0)));
        assert!(!layout.outside((50.0, 50.0)));
    }

    #[test]
    fn a_slot_past_the_edge_is_reported() {
        let layout = MenuLayout::new(176.0, 166.0).player_inventory(8.0, 103.0);
        assert_eq!(layout.slots_outside_panel(), (27..36).collect::<Vec<_>>());
    }
}
