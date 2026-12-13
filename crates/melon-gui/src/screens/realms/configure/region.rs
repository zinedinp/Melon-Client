//! `RealmsPreferredRegionSelectionScreen`: the two automatic preferences and each region the
//! service offers, with how well it would serve; Done applies the pick to the Settings tab.

use melon_services::realms::dto::{RealmsRegion, RegionSelectionPreference, ServiceQuality};

use super::super::common::Inbox;
use super::super::common::list::{RowClick, RowList, content};
use super::model::{Message, RegionSelection, quality_of};
use crate::screen::{CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter, SPACING};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Rect, Ui};

/// `ObjectSelectionList`'s default row width and the list's `itemHeight`.
const ROW_WIDTH: f32 = 220.0;
const ROW_HEIGHT: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Done,
    Cancel,
}

/// `RegionSelectionList`'s entries: automatic for the player, for the owner, then each region
/// of `qualities` picked by hand.
#[must_use]
pub fn entries(qualities: &[(RealmsRegion, ServiceQuality)]) -> Vec<RegionSelection> {
    let mut entries = vec![
        RegionSelection::new(RegionSelectionPreference::AutomaticPlayer, None),
        RegionSelection::new(RegionSelectionPreference::AutomaticOwner, None),
    ];
    entries.extend(
        qualities.iter().map(|(region, _)| {
            RegionSelection::new(RegionSelectionPreference::Manual, Some(*region))
        }),
    );
    entries
}

/// `RealmsPreferredRegionSelectionScreen`.
pub struct RealmsPreferredRegionSelectionScreen {
    /// `applySettings`: the configure screen's inbox.
    apply: Inbox<Message>,
    qualities: Vec<(RealmsRegion, ServiceQuality)>,
    entries: Vec<RegionSelection>,
    /// `selection`.
    selection: RegionSelection,
    list: RowList,
    widgets: WidgetSet<Id>,
    layout: HeaderFooter,
}

impl RealmsPreferredRegionSelectionScreen {
    /// `new RealmsPreferredRegionSelectionScreen(parent, applySettings, regionServiceQuality,
    /// currentSelection)`.
    #[must_use]
    pub fn new(
        apply: Inbox<Message>,
        qualities: Vec<(RealmsRegion, ServiceQuality)>,
        current: RegionSelection,
    ) -> Self {
        let entries = entries(&qualities);
        let mut list = RowList::new(ROW_WIDTH, ROW_HEIGHT);
        list.set_heights(vec![ROW_HEIGHT; entries.len()]);
        let mut screen = Self {
            apply,
            qualities,
            entries,
            selection: current,
            list,
            widgets: WidgetSet::new()
                .with_button(Id::Done, Button::sized("gui.done", BUTTON_W, BUTTON_H))
                .with_button(Id::Cancel, Button::sized("gui.cancel", BUTTON_W, BUTTON_H)),
            layout: HeaderFooter::DEFAULT,
        };
        let selected = screen.entries.iter().position(|entry| *entry == current);
        screen.select(selected);
        screen
    }

    /// `RegionSelectionList.setSelected`: the selection follows; Done only with one.
    fn select(&mut self, index: Option<usize>) {
        self.list.select(index);
        if let Some(entry) = index.and_then(|index| self.entries.get(index)) {
            self.selection = *entry;
        }
        self.widgets.set_enabled(Id::Done, index.is_some());
    }

    /// `onDone`.
    fn done(&mut self) -> ScreenAction {
        self.apply.send(Message::Region(self.selection));
        ScreenAction::Back
    }

    fn press(&mut self, id: Id, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match id {
            Id::Done => self.done(),
            Id::Cancel => ScreenAction::Back,
        }
    }
}

impl Screen for RealmsPreferredRegionSelectionScreen {
    /// `init` and `repositionElements`: the list between header and footer, Done and Cancel
    /// in the footer.
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        self.list
            .set_bounds(self.layout.top(), self.layout.bottom(height), width);
        self.widgets.centered_row(
            &[Id::Done, Id::Cancel],
            width,
            self.layout.footer_button_y(height),
            SPACING,
        );
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
        self.list.on_mouse_move(x, y);
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, _ctx: &ScreenContext) {
        self.list.on_mouse_up();
    }

    fn on_scroll(&mut self, delta: f32) {
        self.list.on_scroll(delta);
    }

    fn cursor(&self) -> CursorKind {
        self.widgets
            .cursor()
            .or_else(|| self.list.cursor())
            .unwrap_or_default()
    }

    /// `Entry.mouseClicked`: selected; a double click is Done.
    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if let Some(id) = self.widgets.click(x, y) {
            return self.press(id, ctx);
        }
        match self.list.on_click(x, y) {
            RowClick::Row { index, double } => {
                self.select(Some(index));
                if double {
                    ctx.click();
                    return self.done();
                }
                ScreenAction::None
            }
            RowClick::None | RowClick::Scrollbar => ScreenAction::None,
        }
    }

    /// Up and Down move the selection; `Entry.keyPressed`: Enter on it is Done.
    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => return self.press(id, ctx),
            KeyResult::Taken | KeyResult::Edited(_) => return ScreenAction::None,
            KeyResult::Ignored => {}
        }
        match event {
            TextEvent::Up | TextEvent::Down => {
                let delta = if matches!(event, TextEvent::Up) {
                    -1
                } else {
                    1
                };
                if self.list.move_selection(delta, |_| true) {
                    self.select(self.list.selected());
                }
                ScreenAction::None
            }
            TextEvent::Enter if self.list.selected().is_some() => {
                ctx.click();
                self.done()
            }
            _ => ScreenAction::None,
        }
    }

    fn on_escape(&mut self, _ctx: &ScreenContext) -> Option<ScreenAction> {
        Some(ScreenAction::Back)
    }

    fn draw(&self, ui: &mut Ui, _ctx: &ScreenContext) {
        ui.menu_background();
        let lang = ui.lang;
        ui.title(
            lang.get("mco.configure.world.region_preference.title"),
            self.layout.title_y(),
        );
        self.list.draw(
            ui,
            |_| true,
            |ui, index, rect, _hovered| {
                let Some(entry) = self.entries.get(index) else {
                    return;
                };
                let row = content(rect);
                ui.text(
                    lang.get(entry.name_key()),
                    row.x + 5.0,
                    row.y + 2.0,
                    [1.0; 4],
                );
                if let Some(quality) = quality_of(&self.qualities, entry.region) {
                    let sprite = ui.assets.realms.service_quality(quality);
                    ui.sprite(
                        sprite,
                        Rect::new(row.right() - 18.0, row.y + 2.0, 10.0, 8.0),
                    );
                }
            },
        );
        self.widgets.draw(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qualities() -> Vec<(RealmsRegion, ServiceQuality)> {
        vec![
            (RealmsRegion::EastUs, ServiceQuality::Good),
            (RealmsRegion::NorthEurope, ServiceQuality::Great),
        ]
    }

    #[test]
    fn the_automatic_preferences_come_first() {
        let entries = entries(&qualities());
        assert_eq!(entries.len(), 4);
        assert_eq!(
            entries[0].preference,
            RegionSelectionPreference::AutomaticPlayer
        );
        assert_eq!(
            entries[1].preference,
            RegionSelectionPreference::AutomaticOwner
        );
        assert_eq!(
            entries[3],
            RegionSelection::new(
                RegionSelectionPreference::Manual,
                Some(RealmsRegion::NorthEurope)
            )
        );
    }

    #[test]
    fn done_sends_the_selection_back() {
        let inbox = Inbox::new();
        let current = RegionSelection::new(
            RegionSelectionPreference::Manual,
            Some(RealmsRegion::EastUs),
        );
        let mut screen =
            RealmsPreferredRegionSelectionScreen::new(inbox.clone(), qualities(), current);
        assert_eq!(screen.list.selected(), Some(2));
        assert!(screen.widgets.button(Id::Done).enabled);
        screen.select(Some(1));
        assert!(matches!(screen.done(), ScreenAction::Back));
        assert_eq!(
            inbox.take(),
            vec![Message::Region(RegionSelection::new(
                RegionSelectionPreference::AutomaticOwner,
                None
            ))]
        );

        // A region no longer offered: nothing selected, Done off.
        let gone = RegionSelection::new(
            RegionSelectionPreference::Manual,
            Some(RealmsRegion::JapanEast),
        );
        let screen = RealmsPreferredRegionSelectionScreen::new(inbox, qualities(), gone);
        assert_eq!(screen.list.selected(), None);
        assert!(!screen.widgets.button(Id::Done).enabled);
    }
}
