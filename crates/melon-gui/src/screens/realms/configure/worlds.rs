//! `RealmsWorldsTab`: the four slot buttons (three worlds and the minigame) over World Options,
//! World Backups and Reset World / New World / Switch Minigame.
//!
//! The tab's buttons live in the configure screen's widget set ([`Id::Options`],
//! [`Id::Backup`], [`Id::ResetWorld`]); the slots are drawn here with
//! [`slot_button::draw`]. What the buttons and slots open is the screen's
//! ([`super::screen`]), through the [`hooks`](super::super::hooks).

use melon_services::realms::dto::RealmsServer;
use miraculix::cast::Cast;

use super::super::common::slot_button::{self, MINIGAME_SLOT, SlotAction, SlotState};
use super::super::common::text::RealmsText;
use super::screen::Id;
use crate::screen::ScreenContext;
use crate::widgets::layout::{BUTTON_H, BUTTON_W};
use crate::widgets::set::WidgetSet;
use crate::widgets::{Rect, Ui};

/// `RealmsWorldsTab`'s outer grid spacing, the slot grid's, the button grid's.
const SPACING: f32 = 20.0;
const SLOT_SPACING: f32 = 16.0;
const BUTTON_SPACING: f32 = 8.0;
/// `realmsWorldSlotButton.setSize(80, 80)` for the active slot, `(50, 50)` for the others.
const ACTIVE_SLOT_SIZE: f32 = 80.0;
const SLOT_SIZE: f32 = 50.0;
/// The tab's buttons, top to bottom.
pub const BUTTONS: [Id; 3] = [Id::Options, Id::Backup, Id::ResetWorld];

/// `updateData`'s button states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldsButtons {
    /// `optionsButton.active`.
    pub options: bool,
    /// `backupButton.active`.
    pub backup: bool,
    /// `resetWorldButton.active` and its message's key.
    pub reset: bool,
    pub reset_label: &'static str,
}

/// `RealmsWorldsTab.updateData`'s buttons for `server`.
#[must_use]
pub fn buttons(server: &RealmsServer) -> WorldsButtons {
    let minigame = server.is_minigame_active();
    let empty_slot = server
        .slots
        .get(&server.active_slot)
        .is_some_and(|slot| slot.options.empty);
    let reset_label = if minigame {
        "mco.configure.world.buttons.switchminigame"
    } else if empty_slot {
        "mco.configure.world.buttons.newworld"
    } else {
        "mco.configure.world.buttons.resetworld"
    };
    WorldsButtons {
        options: !server.expired && !minigame,
        backup: !minigame,
        reset: !server.expired,
        reset_label,
    }
}

/// What a slot's press does (`createSlotButton`'s `onPress`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotChoice {
    /// `switchToMinigame`.
    Minigame,
    /// `switchToEmptySlot(slot)`.
    EmptySlot(i32),
    /// `switchToFullSlot(slot)`.
    FullSlot(i32),
}

/// `createSlotButton`'s `onPress` for slot `slot` in `state`: nothing unless it can be switched to.
#[must_use]
pub fn slot_choice(state: &SlotState, slot: i32) -> Option<SlotChoice> {
    match state.action {
        SlotAction::Nothing => None,
        SlotAction::SwitchSlot if state.minigame => Some(SlotChoice::Minigame),
        SlotAction::SwitchSlot if state.empty => Some(SlotChoice::EmptySlot(slot)),
        SlotAction::SwitchSlot => Some(SlotChoice::FullSlot(slot)),
    }
}

/// One `RealmsWorldSlotButton`.
#[derive(Debug)]
struct Slot {
    index: i32,
    state: SlotState,
    rect: Rect,
}

/// `RealmsWorldsTab`.
#[derive(Debug)]
pub struct WorldsTab {
    slots: Vec<Slot>,
}

impl WorldsTab {
    /// `new RealmsWorldsTab(configurationScreen, minecraft, serverData)`.
    #[must_use]
    pub(crate) fn new(server: &RealmsServer, widgets: &mut WidgetSet<Id>) -> Self {
        let slots = (1..=MINIGAME_SLOT)
            .map(|index| Slot {
                index,
                state: SlotState::new(server, index),
                rect: Rect::new(0.0, 0.0, ACTIVE_SLOT_SIZE, ACTIVE_SLOT_SIZE),
            })
            .collect();
        let mut tab = Self { slots };
        tab.update_data(server, widgets);
        tab
    }

    /// `updateData(serverData)` (and `onSelected`).
    pub(crate) fn update_data(&mut self, server: &RealmsServer, widgets: &mut WidgetSet<Id>) {
        let states = buttons(server);
        widgets.set_enabled(Id::Options, states.options);
        widgets.set_enabled(Id::ResetWorld, states.reset);
        widgets.button_mut(Id::ResetWorld).label = states.reset_label.into();
        widgets.set_enabled(Id::Backup, states.backup);
        for slot in &mut self.slots {
            slot.state = SlotState::new(server, slot.index);
            let size = if slot.state.active_slot {
                ACTIVE_SLOT_SIZE
            } else {
                SLOT_SIZE
            };
            slot.rect.w = size;
            slot.rect.h = size;
        }
    }

    /// `GridLayoutTab.doLayout` in `area`: the slots in a row aligned to its bottom, 16 apart;
    /// 20 below, the buttons centred under them, 8 apart.
    pub(crate) fn layout(&mut self, area: Rect, widgets: &mut WidgetSet<Id>) {
        let count = self.slots.len().saturating_sub(1).nearest_as::<f32>();
        let slots_w = self.slots.iter().map(|slot| slot.rect.w).sum::<f32>() + SLOT_SPACING * count;
        let slots_h = self
            .slots
            .iter()
            .map(|slot| slot.rect.h)
            .fold(0.0, f32::max);
        let buttons_h = BUTTON_H * 3.0 + BUTTON_SPACING * 2.0;
        let grid_w = slots_w.max(BUTTON_W);
        let grid_h = slots_h + SPACING + buttons_h;
        let x = area.x + ((area.w - grid_w) * 0.5).trunc();
        let y = area.y + ((area.h - grid_h) / 6.0).trunc();
        let mut slot_x = x;
        for slot in &mut self.slots {
            slot.rect.x = slot_x;
            slot.rect.y = y + slots_h - slot.rect.h;
            slot_x += slot.rect.w + SLOT_SPACING;
        }
        let button_x = x + ((grid_w - BUTTON_W) * 0.5).trunc();
        widgets.column(
            &BUTTONS,
            button_x,
            y + slots_h + SPACING,
            BUTTON_H + BUTTON_SPACING,
        );
    }

    /// The slot under `(x, y)` that can be pressed, and what pressing it does.
    #[must_use]
    pub fn click(&self, x: f32, y: f32) -> Option<SlotChoice> {
        self.slots
            .iter()
            .find(|slot| slot.rect.contains(x, y))
            .and_then(|slot| slot_choice(&slot.state, slot.index))
    }

    /// Whether the mouse is over a slot that can be pressed.
    #[must_use]
    pub fn hovers_slot(&self, x: f32, y: f32) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.rect.contains(x, y) && slot.state.is_active())
    }

    /// The slots, and the hovered one's tooltip.
    pub fn draw(&self, ui: &mut Ui, ctx: &ScreenContext, mouse: (f32, f32)) {
        let mut tooltip = None;
        for slot in &self.slots {
            let hovered = slot.rect.contains(mouse.0, mouse.1);
            let name = RealmsText::from(slot.state.slot_name.clone()).plain(ctx.lang);
            slot_button::draw(ui, ctx, slot.rect, &slot.state, slot.index, hovered, &name);
            if hovered && let Some(key) = slot.state.tooltip_key() {
                tooltip = Some((key, slot.rect));
            }
        }
        if let Some((key, rect)) = tooltip {
            let text = ctx.lang.get(key).to_owned();
            ui.widget_tooltip(&text, mouse, rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use melon_services::realms::dto::{RealmsSlot, WorldType};

    fn server() -> RealmsServer {
        let mut server = RealmsServer::parse("{}");
        for slot in 1..=3 {
            let mut realm_slot = RealmsSlot::defaults(slot);
            realm_slot.options.empty = slot == 3;
            server.slots.insert(slot, realm_slot);
        }
        server.active_slot = 1;
        server
    }

    #[test]
    fn buttons_follow_the_slot_and_the_minigame() {
        let mut server = server();
        assert_eq!(
            buttons(&server),
            WorldsButtons {
                options: true,
                backup: true,
                reset: true,
                reset_label: "mco.configure.world.buttons.resetworld",
            }
        );
        server.active_slot = 3;
        assert_eq!(
            buttons(&server).reset_label,
            "mco.configure.world.buttons.newworld"
        );
        server.world_type = WorldType::Minigame;
        let minigame = buttons(&server);
        assert_eq!(
            minigame.reset_label,
            "mco.configure.world.buttons.switchminigame"
        );
        assert!(!minigame.options && !minigame.backup && minigame.reset);
        server.world_type = WorldType::Normal;
        server.expired = true;
        let expired = buttons(&server);
        assert!(!expired.options && !expired.reset && expired.backup);
    }

    #[test]
    fn slots_switch_by_what_they_hold() {
        let mut server = server();
        assert_eq!(slot_choice(&SlotState::new(&server, 1), 1), None, "active");
        assert_eq!(
            slot_choice(&SlotState::new(&server, 2), 2),
            Some(SlotChoice::FullSlot(2))
        );
        assert_eq!(
            slot_choice(&SlotState::new(&server, 3), 3),
            Some(SlotChoice::EmptySlot(3))
        );
        assert_eq!(
            slot_choice(&SlotState::new(&server, MINIGAME_SLOT), MINIGAME_SLOT),
            Some(SlotChoice::Minigame)
        );
        server.expired = true;
        assert_eq!(
            slot_choice(&SlotState::new(&server, 3), 3),
            None,
            "an empty slot of an expired realm"
        );
        server.expired = false;
        server.world_type = WorldType::Minigame;
        assert_eq!(
            slot_choice(&SlotState::new(&server, MINIGAME_SLOT), MINIGAME_SLOT),
            None,
            "the running minigame"
        );
        assert_eq!(
            slot_choice(&SlotState::new(&server, 1), 1),
            Some(SlotChoice::FullSlot(1))
        );
    }

    #[test]
    fn the_active_slot_is_bigger_and_the_row_bottom_aligned() {
        let server = server();
        let mut widgets = super::super::screen::widgets();
        let mut tab = WorldsTab::new(&server, &mut widgets);
        tab.layout(Rect::new(0.0, 24.0, 400.0, 183.0), &mut widgets);
        let sizes: Vec<f32> = tab.slots.iter().map(|slot| slot.rect.w).collect();
        assert_eq!(sizes, [80.0, 50.0, 50.0, 50.0]);
        // 80 + 3 * 50 + 3 * 16 = 278 wide, 80 + 20 + 76 = 176 high.
        assert_eq!((tab.slots[0].rect.x, tab.slots[0].rect.y), (61.0, 25.0));
        assert_eq!((tab.slots[1].rect.x, tab.slots[1].rect.y), (157.0, 55.0));
        let options = widgets.button(Id::Options);
        assert_eq!((options.x, options.y), (125.0, 125.0));
        assert_eq!(widgets.button(Id::ResetWorld).y, 125.0 + 56.0);
        assert_eq!(tab.click(160.0, 60.0), Some(SlotChoice::FullSlot(2)));
        assert_eq!(tab.click(70.0, 30.0), None);
    }
}
